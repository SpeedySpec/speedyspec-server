//! Two installations behind one runtime front, end to end, with the real binaries: `speedyspec-php-runtime front`
//! over the hub's fixture (`tests/fixtures/members/`), which starts the hub's workers and, when a request names a
//! connected installation, that installation's own workers.
//!
//! The hub signs its users in with the fixture's fake authentication (an `e2e_user` cookie its must-use plugin reads
//! on `determine_current_user`), since no `Authentication` is bound in a worker; everything after that is the
//! runtime's own: the front's admit hop, the launch with the sealed password, the member pool, the hub's assertion,
//! the member's sign-in with a linked local user and its role, the link recorded at the hub, the read-only refusal
//! and lock, and the member's own blog.
//!
//! - [`two_installations_behind_one_front`] needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, a user that may create
//!   databases and users, as CI's `root`); it skips without it. It makes two databases beside the URL's
//!   (`<db>_front_hub` and `<db>_front_members`, the second holding both installations under their own table
//!   prefixes), and a database user for each with a random password, so either password showing up in a log line or
//!   an answer is found.
//! - [`the_front_serves_the_hub_fixture_without_a_database`] runs everywhere: the same front and fixture with no
//!   database, so the hub serves its router and the members routes answer 501.
//!
//! The runtime's workers have no SQLite path: `WpDbConfig` builds only `mysql://` URLs, the worker registers only the
//! MySQL engine, and a member's connection is a MySQL host, database and user (`DatabaseConnection`).

mod support;

use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use mysql::prelude::Queryable;
use speedyspec_admin_members::{GRANT_APPLIED_META, LINK_META, link_mark};
use speedyspec_admin_members_contracts::InstallationId;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_front_wire::{ADMIT_HEADER, MEMBER_LINK_HEADER};

/// The hub's installation id.
const HUB: &str = "00000000-0000-4000-8000-00000000e2e0";
/// The read-write installation (its site directory is in the fixture's `installations/`).
const RW: &str = "00000000-0000-4000-8000-00000000e2e1";
/// The read-only installation.
const RO: &str = "00000000-0000-4000-8000-00000000e2e2";
/// The hub's Secrets API master key (32 bytes, base64): the members' passwords are kept under it.
const SECRETS_KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
/// The hub's super admin, signed in by the fixture's fake authentication.
const ADMIN: &str = "e2e_user=1";
/// The hub's second user, a subscriber at the hub, granted `editor` on the read-write installation.
const EDITOR: &str = "e2e_user=2";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/members")
}

fn id(text: &str) -> InstallationId {
    InstallationId::parse(text).unwrap()
}

/// 32 random hex characters, for a database password nobody else knows.
fn random_password() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    (0..2)
        .map(|i| RandomState::new().hash_one((nanos, std::process::id(), i)))
        .map(|n| format!("{n:016x}"))
        .collect()
}

/// `src` copied to `dst`, recursively.
fn copy_tree(src: &Path, dst: &Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}

// ---- The front ---------------------------------------------------------------------------------------------------

/// One answer the client got from the front.
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
    /// Everything the client received, the head included.
    raw: String,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|_| panic!("not JSON: {} {}", self.status, self.raw))
    }
}

/// A running front over a copy of the fixture's site directories; killed (and its workers with it) when dropped.
struct Front {
    child: Child,
    socket: PathBuf,
    script: PathBuf,
    /// The front's standard error, which its workers share: every log line of the run.
    log: Arc<Mutex<Vec<u8>>>,
    /// Every answer the client got, head and body.
    seen: Vec<String>,
    _dir: tempfile::TempDir,
}

impl Front {
    /// Starts `front --spec-stdin` with the hub's `env` (the spec goes on standard input, never in argv).
    fn start(env: Vec<(String, String)>) -> Front {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(&fixture().join("hub"), &dir.path().join("hub"));
        copy_tree(
            &fixture().join("installations"),
            &dir.path().join("installations"),
        );
        let release = fixture().join("app").canonicalize().unwrap();
        let socket = dir.path().join("front.sock");
        let mut env = env;
        env.extend(
            [
                ("SPEEDYSPEC_APP_ROLE", "admin-api".to_string()),
                ("SPEEDYSPEC_INSTALLATION_ID", HUB.to_string()),
                (
                    "SPEEDYSPEC_INSTALLATIONS_ROOT",
                    dir.path().join("installations").display().to_string(),
                ),
                ("SPEEDYSPEC_FRONT_HUB_MIN", "1".to_string()),
                ("SPEEDYSPEC_FRONT_HUB_MAX", "2".to_string()),
                ("SPEEDYSPEC_FRONT_MEMBER_MAX", "1".to_string()),
                ("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "60".to_string()),
                ("SPEEDYSPEC_SECRETS_KEY", SECRETS_KEY.to_string()),
                ("PATH", std::env::var("PATH").unwrap_or_default()),
            ]
            .map(|(key, value)| (key.to_string(), value)),
        );
        let spec = serde_json::json!({
            "contract": 1, "app": "e2e-hub", "socket": socket, "release_dir": release,
            "site_dir": dir.path().join("hub"), "ini": {}, "bindings": [], "env": env,
        })
        .to_string();
        let mut child = Command::new(support::BIN)
            .args(["front", "--spec-stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(spec.as_bytes())
            .unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let mut stderr = child.stderr.take().unwrap();
        let sink = log.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        Front {
            child,
            socket,
            script: release.join("index.php"),
            log,
            seen: Vec::new(),
            _dir: dir,
        }
    }

    fn log_text(&self) -> String {
        String::from_utf8_lossy(&self.log.lock().unwrap()).into_owned()
    }

    /// Waits until the front answers FastCGI management requests.
    async fn ready(&mut self) {
        let started = Instant::now();
        while Client::get_values(&self.socket, &["FCGI_MPXS_CONNS"])
            .await
            .is_err()
        {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("the front exited: {status}\n{}", self.log_text());
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the front never answered\n{}",
                self.log_text()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// `method uri` as the web server would send it, signed in by `cookie`, with a JSON `body`.
    async fn send(
        &mut self,
        method: &str,
        uri: &str,
        cookie: Option<&str>,
        body: Option<&str>,
    ) -> Reply {
        let query = uri.split_once('?').map_or("", |(_, q)| q);
        let body = body.unwrap_or_default().to_owned();
        let length = body.len().to_string();
        let script = self.script.display().to_string();
        let root = self.script.parent().unwrap().display().to_string();
        let mut params: Vec<(&str, &str)> = vec![
            ("GATEWAY_INTERFACE", "CGI/1.1"),
            ("SERVER_PROTOCOL", "HTTP/1.1"),
            ("SERVER_SOFTWARE", "e2e"),
            ("REQUEST_METHOD", method),
            ("REQUEST_URI", uri),
            ("QUERY_STRING", query),
            ("SCRIPT_FILENAME", &script),
            ("SCRIPT_NAME", "/index.php"),
            ("DOCUMENT_ROOT", &root),
            ("SERVER_NAME", "hub.test"),
            ("SERVER_PORT", "443"),
            ("HTTPS", "on"),
            ("REQUEST_SCHEME", "https"),
            ("HTTP_HOST", "hub.test"),
            ("REMOTE_ADDR", "127.0.0.1"),
            ("REMOTE_PORT", "50000"),
            ("CONTENT_LENGTH", &length),
        ];
        if !body.is_empty() {
            params.push(("CONTENT_TYPE", "application/json"));
        }
        if let Some(cookie) = cookie {
            params.push(("HTTP_COOKIE", cookie));
        }
        let params: Vec<(Vec<u8>, Vec<u8>)> = params
            .into_iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec()))
            .collect();
        let stream = futures_util::stream::iter(
            (!body.is_empty()).then(|| Ok::<_, std::io::Error>(Bytes::from(body))),
        );
        let exchange = async {
            let mut response = Client::request(&self.socket, params, stream).await.unwrap();
            let mut stdout = Vec::new();
            while let Some(event) = response.next().await {
                if let Event::Stdout(bytes) = event.unwrap() {
                    stdout.extend_from_slice(&bytes);
                }
            }
            stdout
        };
        let stdout = tokio::time::timeout(Duration::from_secs(90), exchange)
            .await
            .unwrap_or_else(|_| {
                panic!("{method} {uri}: no answer within 90 s\n{}", self.log_text())
            });
        let raw = String::from_utf8_lossy(&stdout).into_owned();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
        let headers: Vec<(String, String)> = head
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
            .collect();
        let status = headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("Status"))
            .and_then(|(_, v)| v.split_whitespace().next()?.parse().ok())
            .unwrap_or(200);
        let reply = Reply {
            status,
            headers,
            body: body.to_owned(),
            raw: raw.clone(),
        };
        // The front's own internal hops are never the client's to see.
        for internal in [ADMIT_HEADER, MEMBER_LINK_HEADER] {
            assert!(
                reply.header(internal).is_none(),
                "{method} {uri}: the client got {internal}\n{raw}"
            );
        }
        assert!(
            !raw.contains("sealed_password") && !raw.contains("sealedPassword"),
            "{method} {uri}: the client got a launch answer\n{raw}"
        );
        self.seen.push(raw);
        reply
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        self.child.kill().ok();
        self.child.wait().ok();
    }
}

/// Every `label` in a router answer's menu, at any depth.
fn menu_labels(router: &serde_json::Value) -> Vec<String> {
    fn walk(entries: &serde_json::Value, out: &mut Vec<String>) {
        for entry in entries.as_array().into_iter().flatten() {
            if let Some(label) = entry["label"].as_str() {
                out.push(label.to_owned());
            }
            walk(&entry["children"], out);
        }
    }
    let mut out = Vec::new();
    walk(&router["menu"], &mut out);
    out
}

/// Asserts `reply` is a router answer (200) whose menu has every label in `shown` and none in `hidden`.
fn assert_menu(what: &str, reply: &Reply, shown: &[&str], hidden: &[&str]) {
    assert_eq!(reply.status, 200, "{what}: {}", reply.raw);
    let labels = menu_labels(&reply.json());
    for label in shown {
        assert!(
            labels.iter().any(|l| l == label),
            "{what}: no {label} in {labels:?}"
        );
    }
    for label in hidden {
        assert!(
            !labels.iter().any(|l| l == label),
            "{what}: {label} in {labels:?}"
        );
    }
}

// ---- Without a database ------------------------------------------------------------------------------------------

/// The front over the hub's fixture with no database: the hub's own router shows the hub's entry through the front,
/// signed in by the fixture; a member route is admitted by the hub, whose members store is unbound, so the client
/// gets the hub's 501 (and nothing of the admit hop).
#[tokio::test(flavor = "current_thread")]
async fn the_front_serves_the_hub_fixture_without_a_database() {
    let mut front = Front::start(Vec::new());
    front.ready().await;

    let router = front
        .send("GET", "/wp-json/ss-admin-api/v1/router", Some(ADMIN), None)
        .await;
    assert_menu("hub router", &router, &["E2E Hub Entry"], &["E2E RW Tools"]);
    assert_eq!(router.json()["user"]["id"], 1, "{}", router.raw);

    let signed_out = front
        .send("GET", "/wp-json/ss-admin-api/v1/router", None, None)
        .await;
    assert_eq!(signed_out.status, 401, "{}", signed_out.raw);

    let member = front
        .send(
            "GET",
            "/wp-json/ss-admin-api/v1/sites/2/router",
            Some(ADMIN),
            None,
        )
        .await;
    assert_eq!(member.status, 501, "{}\n{}", member.raw, front.log_text());
    assert_eq!(
        member.json()["code"],
        "ss_admin_unavailable",
        "{}",
        member.raw
    );
    assert_eq!(member.json()["data"]["area"], "members", "{}", member.raw);
}

/// speedyspec-server retires a release's front with SIGTERM: the front stops accepting, finishes, stops its workers
/// and exits cleanly, its socket gone.
#[tokio::test(flavor = "current_thread")]
async fn the_front_drains_and_exits_on_sigterm() {
    let mut front = Front::start(Vec::new());
    front.ready().await;
    let router = front
        .send("GET", "/wp-json/ss-admin-api/v1/router", Some(ADMIN), None)
        .await;
    assert_eq!(router.status, 200, "{}", router.raw);
    let pid = libc::pid_t::try_from(front.child.id()).unwrap();
    // SAFETY: signalling our own child process, not yet reaped, by its pid.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(status) = front.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the front did not exit");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(status.success(), "{status}\n{}", front.log_text());
    assert!(!front.socket.exists(), "the socket is removed");
    assert!(
        front.log_text().contains("php_front_drained"),
        "{}",
        front.log_text()
    );
}

// ---- With MySQL --------------------------------------------------------------------------------------------------

/// The test MySQL server, as root, and what the test made on it.
struct Mysql {
    root: mysql::Conn,
    /// `host[:port]`, as `DB_HOST` names it.
    host: String,
    hub_db: String,
    members_db: String,
    hub_password: String,
    member_password: String,
}

/// The hub's user and the members' user.
const HUB_USER: &str = "ss_e2e_hub";
const MEMBER_USER: &str = "ss_e2e_member";

/// WordPress's options, users and usermeta tables under `prefix` in `db`.
fn wordpress_tables(conn: &mut mysql::Conn, db: &str, prefix: &str) {
    for statement in [
        format!(
            "CREATE TABLE `{db}`.`{prefix}options` (option_id bigint(20) unsigned NOT NULL auto_increment, option_name varchar(191) NOT NULL default '', option_value longtext NOT NULL, autoload varchar(20) NOT NULL default 'yes', PRIMARY KEY (option_id), UNIQUE KEY option_name (option_name), KEY autoload (autoload)) DEFAULT CHARSET=utf8mb4"
        ),
        format!(
            "CREATE TABLE `{db}`.`{prefix}users` (ID bigint(20) unsigned NOT NULL auto_increment, user_login varchar(60) NOT NULL default '', user_pass varchar(255) NOT NULL default '', user_nicename varchar(50) NOT NULL default '', user_email varchar(100) NOT NULL default '', user_url varchar(100) NOT NULL default '', user_registered datetime NOT NULL default '2026-01-01 00:00:00', user_activation_key varchar(255) NOT NULL default '', user_status int(11) NOT NULL default '0', display_name varchar(250) NOT NULL default '', PRIMARY KEY (ID), KEY user_login_key (user_login), KEY user_nicename (user_nicename), KEY user_email (user_email)) DEFAULT CHARSET=utf8mb4"
        ),
        format!(
            "CREATE TABLE `{db}`.`{prefix}usermeta` (umeta_id bigint(20) unsigned NOT NULL auto_increment, user_id bigint(20) unsigned NOT NULL default '0', meta_key varchar(255) default NULL, meta_value longtext, PRIMARY KEY (umeta_id), KEY user_id (user_id), KEY meta_key (meta_key(191))) DEFAULT CHARSET=utf8mb4"
        ),
    ] {
        conn.query_drop(statement).unwrap();
    }
}

/// `value` as PHP's `serialize()` writes a string.
fn php_string(value: &str) -> String {
    format!("s:{}:\"{value}\";", value.len())
}

/// The roles option: administrator, editor and subscriber with the capabilities the test needs.
fn php_roles() -> String {
    let roles: [(&str, &str, &[&str]); 3] = [
        (
            "administrator",
            "Administrator",
            &[
                "read",
                "edit_posts",
                "edit_others_posts",
                "manage_options",
                "list_users",
                "create_users",
                "edit_users",
                "promote_users",
                "delete_users",
            ],
        ),
        (
            "editor",
            "Editor",
            &["read", "edit_posts", "edit_others_posts"],
        ),
        ("subscriber", "Subscriber", &["read"]),
    ];
    let mut out = format!("a:{}:{{", roles.len());
    for (slug, name, caps) in roles {
        out.push_str(&php_string(slug));
        out.push_str("a:2:{");
        out.push_str(&php_string("name"));
        out.push_str(&php_string(name));
        out.push_str(&php_string("capabilities"));
        out.push_str(&format!("a:{}:{{", caps.len()));
        for cap in caps {
            out.push_str(&php_string(cap));
            out.push_str("b:1;");
        }
        out.push_str("}}");
    }
    out.push('}');
    out
}

/// The capabilities meta of a user with `role`.
fn php_role(role: &str) -> String {
    format!("a:1:{{{}b:1;}}", php_string(role))
}

/// A site's options: its URLs and name, the formats the router reads, the roles and the default role.
fn site_options(conn: &mut mysql::Conn, db: &str, prefix: &str, home: &str, name: &str) {
    let options = [
        ("siteurl", home.to_owned()),
        ("home", home.to_owned()),
        ("blogname", name.to_owned()),
        ("date_format", "Y-m-d".to_owned()),
        ("time_format", "H:i".to_owned()),
        ("start_of_week", "1".to_owned()),
        ("default_role", "subscriber".to_owned()),
        (&format!("{prefix}user_roles"), php_roles()),
    ];
    for (option, value) in options {
        conn.exec_drop(
            format!("INSERT INTO `{db}`.`{prefix}options` (option_name, option_value, autoload) VALUES (?, ?, 'yes')"),
            (option, value),
        )
        .unwrap();
    }
}

/// A user with `role` on the site under `prefix`.
fn site_user(
    conn: &mut mysql::Conn,
    db: &str,
    prefix: &str,
    (id, login, email, name): (u64, &str, &str, &str),
    role: &str,
) {
    conn.exec_drop(
        format!("INSERT INTO `{db}`.`{prefix}users` (ID, user_login, user_nicename, user_email, display_name) VALUES (?, ?, ?, ?, ?)"),
        (id, login, login, email, name),
    )
    .unwrap();
    conn.exec_drop(
        format!(
            "INSERT INTO `{db}`.`{prefix}usermeta` (user_id, meta_key, meta_value) VALUES (?, ?, ?)"
        ),
        (id, format!("{prefix}capabilities"), php_role(role)),
    )
    .unwrap();
}

impl Mysql {
    /// Makes both databases and both users afresh and seeds them; `None` without `SPEEDYSPEC_TEST_MYSQL_URL`.
    fn prepare() -> Option<Mysql> {
        let url = std::env::var("SPEEDYSPEC_TEST_MYSQL_URL").ok()?;
        let (_, rest) = url.split_once("://").expect("a mysql:// URL");
        let (_, rest) = rest.rsplit_once('@').expect("the URL names a user");
        let (host, name) = rest.split_once('/').expect("the URL names a database");
        let mut root =
            mysql::Conn::new(mysql::Opts::from_url(&url).expect("a MySQL URL")).expect("MySQL");
        let hub_db = format!("{name}_front_hub");
        let members_db = format!("{name}_front_members");
        let hub_password = random_password();
        let member_password = random_password();
        for (db, user, password) in [
            (&hub_db, HUB_USER, &hub_password),
            (&members_db, MEMBER_USER, &member_password),
        ] {
            root.query_drop(format!("DROP DATABASE IF EXISTS `{db}`"))
                .unwrap();
            root.query_drop(format!("CREATE DATABASE `{db}` CHARACTER SET utf8mb4"))
                .unwrap();
            root.query_drop(format!("DROP USER IF EXISTS '{user}'@'%'"))
                .unwrap();
            root.query_drop(format!(
                "CREATE USER '{user}'@'%' IDENTIFIED BY '{password}'"
            ))
            .unwrap();
            root.query_drop(format!("GRANT ALL PRIVILEGES ON `{db}`.* TO '{user}'@'%'"))
                .unwrap();
        }

        wordpress_tables(&mut root, &hub_db, "wp_");
        site_options(&mut root, &hub_db, "wp_", "https://hub.test", "E2E Hub");
        site_user(
            &mut root,
            &hub_db,
            "wp_",
            (1, "admin", "admin@hub.test", "Hub Admin"),
            "administrator",
        );
        site_user(
            &mut root,
            &hub_db,
            "wp_",
            (2, "eddie", "eddie@hub.test", "Eddie Editor"),
            "subscriber",
        );

        wordpress_tables(&mut root, &members_db, "rw_");
        site_options(
            &mut root,
            &members_db,
            "rw_",
            "https://rw.test",
            "E2E Read-Write Site",
        );
        wordpress_tables(&mut root, &members_db, "ro_");
        site_options(
            &mut root,
            &members_db,
            "ro_",
            "https://ro.test",
            "E2E Read-Only Site",
        );
        // The read-only installation's local administrator: a read-only connection creates no user, so the hub's
        // grant names this one.
        site_user(
            &mut root,
            &members_db,
            "ro_",
            (1, "ro-admin", "ro-admin@ro.test", "RO Admin"),
            "administrator",
        );

        Some(Mysql {
            root,
            host: host.to_owned(),
            hub_db,
            members_db,
            hub_password,
            member_password,
        })
    }

    /// The hub's `DB_*` environment.
    fn hub_env(&self) -> Vec<(String, String)> {
        [
            ("DB_HOST", self.host.as_str()),
            ("DB_NAME", self.hub_db.as_str()),
            ("DB_USER", HUB_USER),
            ("DB_PASSWORD", self.hub_password.as_str()),
            ("DB_CHARSET", "utf8mb4"),
            ("TABLE_PREFIX", "wp_"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec()
    }

    /// The `members` POST body of the installation `installation` under `prefix`.
    fn member_body(&self, installation: &str, prefix: &str, access: &str, home: &str) -> String {
        serde_json::json!({
            "installation": installation,
            "name": format!("E2E {access}"),
            "home": home,
            "siteUrl": home,
            "access": access,
            "connection": {
                "host": self.host,
                "database": self.members_db,
                "user": MEMBER_USER,
                "tablePrefix": prefix,
                "charset": "utf8mb4",
            },
            "secret": self.member_password,
        })
        .to_string()
    }

    /// The local user `login` on the installation under `prefix`: its id and its capabilities meta.
    fn local_user(&mut self, prefix: &str, login: &str) -> Option<(u64, String)> {
        let db = &self.members_db;
        let id: Option<u64> = self
            .root
            .exec_first(
                format!("SELECT ID FROM `{db}`.`{prefix}users` WHERE user_login = ?"),
                (login,),
            )
            .unwrap();
        let id = id?;
        let caps: Option<String> = self
            .root
            .exec_first(
                format!("SELECT meta_value FROM `{db}`.`{prefix}usermeta` WHERE user_id = ? AND meta_key = ?"),
                (id, format!("{prefix}capabilities")),
            )
            .unwrap();
        Some((id, caps.unwrap_or_default()))
    }

    /// User meta `key` of local user `user` under `prefix`.
    fn local_meta(&mut self, prefix: &str, user: u64, key: &str) -> Option<String> {
        let db = &self.members_db;
        self.root
            .exec_first(
                format!("SELECT meta_value FROM `{db}`.`{prefix}usermeta` WHERE user_id = ? AND meta_key = ?"),
                (user, key),
            )
            .unwrap()
    }

    /// The local user the hub links hub user `user` to on member `member`.
    fn hub_link(&mut self, user: u64, member: u64) -> Option<i64> {
        let db = &self.hub_db;
        self.root
            .exec_first(
                format!("SELECT local_user_id FROM `{db}`.`wp_speedyspec_member_links` WHERE user_id = ? AND member_id = ?"),
                (user, member),
            )
            .unwrap()
    }

    /// Every user meta row under `prefix` with `key`.
    fn meta_count(&mut self, prefix: &str, key: &str) -> u64 {
        let db = &self.members_db;
        self.root
            .exec_first(
                format!("SELECT COUNT(*) FROM `{db}`.`{prefix}usermeta` WHERE meta_key = ?"),
                (key,),
            )
            .unwrap()
            .unwrap_or(0)
    }

    /// How many of the router's cached options (`wp_admin_router_version`, `wp_admin_router_fingerprint`) the
    /// installation under `prefix` holds.
    fn router_options(&mut self, prefix: &str) -> u64 {
        let db = &self.members_db;
        self.root
            .exec_first(
                format!(
                    "SELECT COUNT(*) FROM `{db}`.`{prefix}options` WHERE option_name IN \
                     ('wp_admin_router_version', 'wp_admin_router_fingerprint')"
                ),
                (),
            )
            .unwrap()
            .unwrap_or(0)
    }
}

#[tokio::test(flavor = "current_thread")]
async fn two_installations_behind_one_front() {
    let Some(mut db) = Mysql::prepare() else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let mut front = Front::start(db.hub_env());
    front.ready().await;

    // The hub's own router, before any member: the hub's entry.
    let hub = front
        .send("GET", "/wp-json/ss-admin-api/v1/router", Some(ADMIN), None)
        .await;
    assert_menu("hub router", &hub, &["E2E Hub Entry"], &["E2E RW Tools"]);

    // Two members, through the members routes.
    let created = front
        .send(
            "POST",
            "/wp-json/ss-admin-api/v1/members",
            Some(ADMIN),
            Some(&db.member_body(RW, "rw_", "read-write", "https://rw.test")),
        )
        .await;
    assert_eq!(created.status, 201, "{}\n{}", created.raw, front.log_text());
    let rw = created.json()["id"].as_u64().unwrap();
    assert_eq!(created.json()["secretSet"], true, "{}", created.raw);
    let created = front
        .send(
            "POST",
            "/wp-json/ss-admin-api/v1/members",
            Some(ADMIN),
            Some(&db.member_body(RO, "ro_", "read-only", "https://ro.test")),
        )
        .await;
    assert_eq!(created.status, 201, "{}\n{}", created.raw, front.log_text());
    let ro = created.json()["id"].as_u64().unwrap();
    assert_eq!(created.json()["access"], "read-only", "{}", created.raw);

    // The second hub user is an editor on the read-write member; the super admin's local user on the read-only
    // member is its existing administrator.
    let granted = front
        .send(
            "PUT",
            &format!("/wp-json/ss-admin-api/v1/members/{rw}/grants/2"),
            Some(ADMIN),
            Some(r#"{"role":"editor"}"#),
        )
        .await;
    assert_eq!(granted.status, 200, "{}\n{}", granted.raw, front.log_text());
    let granted = front
        .send(
            "PUT",
            &format!("/wp-json/ss-admin-api/v1/members/{ro}/grants/1"),
            Some(ADMIN),
            Some(r#"{"localLogin":"ro-admin"}"#),
        )
        .await;
    assert_eq!(granted.status, 200, "{}\n{}", granted.raw, front.log_text());

    // The super admin on the read-write member: its workers start, its local user is made and linked, and the menu is
    // the installation's, not the hub's.
    let router = format!("/wp-json/ss-admin-api/v1/sites/{rw}/router");
    let member = front.send("GET", &router, Some(ADMIN), None).await;
    assert_menu(
        "read-write router as the super admin",
        &member,
        &["E2E RW Tools", "E2E RW Posts"],
        &["E2E Hub Entry"],
    );
    let (local, caps) = db
        .local_user("rw_", "admin")
        .unwrap_or_else(|| panic!("no linked local user\n{}", front.log_text()));
    assert!(caps.contains("\"administrator\""), "{caps}");
    assert_eq!(member.json()["user"]["id"], local, "{}", member.raw);
    assert_eq!(
        db.local_meta("rw_", local, LINK_META),
        Some(link_mark(&id(HUB), 1)),
    );
    assert_eq!(
        db.hub_link(1, rw),
        Some(local as i64),
        "{}",
        front.log_text()
    );
    // The link is known now: the next request signs the same user in.
    let again = front.send("GET", &router, Some(ADMIN), None).await;
    assert_menu(
        "read-write router again",
        &again,
        &["E2E RW Tools"],
        &["E2E Hub Entry"],
    );
    assert_eq!(again.json()["user"]["id"], local, "{}", again.raw);

    // The editor: a local user of its own with the granted role, and the editor's menu.
    let member = front.send("GET", &router, Some(EDITOR), None).await;
    assert_menu(
        "read-write router as the editor",
        &member,
        &["E2E RW Posts"],
        &["E2E RW Tools", "E2E Hub Entry"],
    );
    let (editor, caps) = db
        .local_user("rw_", "eddie")
        .unwrap_or_else(|| panic!("no local editor\n{}", front.log_text()));
    assert!(caps.contains("\"editor\""), "{caps}");
    assert!(
        !caps.contains("administrator"),
        "the editor is no administrator: {caps}"
    );
    assert_eq!(db.hub_link(2, rw), Some(editor as i64));
    assert!(db.local_meta("rw_", editor, GRANT_APPLIED_META).is_some());

    // The read-write installation's blog.
    let sites = front
        .send(
            "GET",
            &format!("/wp-json/ss-admin-api/v1/sites/{rw}/sites"),
            Some(ADMIN),
            None,
        )
        .await;
    assert_eq!(sites.status, 200, "{}\n{}", sites.raw, front.log_text());
    let listed = sites.json();
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|site| site["name"] == "E2E Read-Write Site" && site["id"] == 1),
        "{}",
        sites.raw
    );

    // The read-only member: a write is refused at the hub; a read runs on its read-only workers as its existing
    // administrator, writing nothing there.
    let refused = front
        .send(
            "POST",
            &format!("/wp-json/ss-admin-api/v1/sites/{ro}/settings/general"),
            Some(ADMIN),
            Some(r#"{"blogname":"Changed"}"#),
        )
        .await;
    assert_eq!(refused.status, 403, "{}", refused.raw);
    assert_eq!(
        refused.json()["code"],
        "ss_admin_read_only",
        "{}",
        refused.raw
    );
    let sites = front
        .send(
            "GET",
            &format!("/wp-json/ss-admin-api/v1/sites/{ro}/sites"),
            Some(ADMIN),
            None,
        )
        .await;
    assert_eq!(sites.status, 200, "{}\n{}", sites.raw, front.log_text());
    assert!(sites.body.contains("E2E Read-Only Site"), "{}", sites.raw);
    // Its admin opens: the router's version is derived without writing (ruling P46).
    let router = front
        .send(
            "GET",
            &format!("/wp-json/ss-admin-api/v1/sites/{ro}/router"),
            Some(ADMIN),
            None,
        )
        .await;
    assert_menu(
        "read-only member router",
        &router,
        &["E2E RO Entry"],
        &["E2E Hub Entry", "E2E RW Tools"],
    );
    assert_eq!(db.router_options("ro_"), 0, "nothing cached under ro_");
    assert_eq!(db.meta_count("ro_", LINK_META), 0);
    assert_eq!(db.meta_count("ro_", GRANT_APPLIED_META), 0);
    assert_eq!(db.hub_link(1, ro), None);
    // Without a grant, the editor has no access to the read-only member.
    let forbidden = front
        .send(
            "GET",
            &format!("/wp-json/ss-admin-api/v1/sites/{ro}/sites"),
            Some(EDITOR),
            None,
        )
        .await;
    assert_eq!(forbidden.status, 403, "{}", forbidden.raw);
    assert_eq!(
        forbidden.json()["code"],
        "ss_admin_member_forbidden",
        "{}",
        forbidden.raw
    );

    // The hub's own router is still the hub's.
    let hub = front
        .send("GET", "/wp-json/ss-admin-api/v1/router", Some(ADMIN), None)
        .await;
    assert_menu(
        "hub router after the members",
        &hub,
        &["E2E Hub Entry"],
        &["E2E RW Tools", "E2E RW Posts"],
    );

    // Neither database password in any answer or log line (the front's and its workers', which share its stderr).
    front.child.kill().ok();
    front.child.wait().ok();
    // Let the reader take what the workers wrote last.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let log = front.log_text();
    for (what, password) in [
        ("the hub's database password", &db.hub_password),
        ("the member's database password", &db.member_password),
    ] {
        assert!(
            !log.contains(password.as_str()),
            "{what} in the log:\n{log}"
        );
        for answer in &front.seen {
            assert!(
                !answer.contains(password.as_str()),
                "{what} in an answer:\n{answer}"
            );
        }
    }
}

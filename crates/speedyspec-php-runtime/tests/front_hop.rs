//! Member code runs as the front's OS user, so it can open the front's sockets and its hub workers' sockets. With the
//! real binaries (`speedyspec-php-runtime front` over the hub's fixture, `tests/fixtures/members/`, and the cron
//! endpoint), this checks that none of it reaches what only speedyspec-server may call: the gate's revocation feed
//! (`gate/changes`), the migrate endpoint and the cron endpoint.
//!
//! - Through the main socket an empty or missing `REMOTE_ADDR` arrives as `0.0.0.0`: not the server.
//! - A hub or lane worker's own socket serves the front's tagged requests alone (`speedyspec_front_wire::hop`): a
//!   request sent there directly is refused 403 `ss_front_hop_refused`, before any endpoint or script runs.
//! - The internal socket's lanes still serve speedyspec-server's own calls.
//!
//! Runs everywhere: no database.

mod support;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bytes::Bytes;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_front_wire::server::LANE_PARAM;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/members")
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

/// What the cron endpoint loads once the caller is the server: a stand-in that says so.
const WP_LOAD: &str = "<?php\necho json_encode( array( 'cron' => 'ran' ) );\nexit;\n";

/// The front, its sockets, and the release the hub serves.
struct Front {
    child: Child,
    socket: PathBuf,
    internal: PathBuf,
    release: PathBuf,
    dir: tempfile::TempDir,
}

impl Drop for Front {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One answer: its status and body.
#[derive(Debug)]
struct Reply {
    status: u16,
    body: String,
}

impl Reply {
    fn code(&self) -> String {
        serde_json::from_str::<serde_json::Value>(&self.body).map_or_else(
            |_| String::new(),
            |json| json["code"].as_str().unwrap_or_default().to_owned(),
        )
    }
}

impl Front {
    async fn start() -> Front {
        let dir = tempfile::Builder::new()
            .prefix("sshop")
            .tempdir_in("/tmp")
            .unwrap();
        // The fixture's release in place (it requires files beside it); the cron endpoint in the site's wp-content,
        // where a worker runs scripts from too.
        let release = fixture().join("app").canonicalize().unwrap();
        copy_tree(&fixture().join("hub"), &dir.path().join("hub"));
        let cron = dir.path().join("hub/wp-content/cron");
        std::fs::create_dir_all(&cron).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../speedyspec-wp-cron-php/src/endpoint.php"),
            cron.join("speedyspec-cron.php"),
        )
        .unwrap();
        std::fs::write(cron.join("wp-load.php"), WP_LOAD).unwrap();
        let socket = dir.path().join("f.sock");
        let internal = dir.path().join("i.sock");
        let env: Vec<(String, String)> = [
            ("SPEEDYSPEC_APP_ROLE", "admin-api".to_owned()),
            (
                "SPEEDYSPEC_FRONT_INTERNAL_LISTEN",
                format!("unix:{}", internal.display()),
            ),
            ("SPEEDYSPEC_FRONT_HUB_MIN", "1".to_owned()),
            ("SPEEDYSPEC_FRONT_HUB_MAX", "1".to_owned()),
            ("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "60".to_owned()),
            ("PATH", std::env::var("PATH").unwrap_or_default()),
        ]
        .map(|(key, value)| (key.to_owned(), value))
        .into();
        let spec = serde_json::json!({
            "contract": 1, "app": "hop-hub", "socket": socket, "release_dir": release,
            "site_dir": dir.path().join("hub"), "ini": {}, "bindings": [], "env": env,
        })
        .to_string();
        let mut child = Command::new(support::BIN)
            .args(["front", "--spec-stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(dir.path().join("front.log")).unwrap())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(spec.as_bytes())
            .unwrap();
        let mut front = Front {
            child,
            socket,
            internal,
            release,
            dir,
        };
        for socket in [front.socket.clone(), front.internal.clone()] {
            front.ready(&socket).await;
        }
        front
    }

    async fn ready(&mut self, socket: &Path) {
        let started = Instant::now();
        while Client::get_values(socket, &["FCGI_MPXS_CONNS"])
            .await
            .is_err()
        {
            if let Ok(Some(status)) = self.child.try_wait() {
                panic!("the front exited: {status}");
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the front never answered"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The front's and its workers' log so far.
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("front.log")).unwrap_or_default()
    }

    /// The hub's workers' sockets (the hub pool's and the lanes'), as member code finds them beside its own.
    fn hub_worker_sockets(&self) -> Vec<PathBuf> {
        let workers = self.dir.path().join("f.sock.workers");
        let mut sockets: Vec<PathBuf> = std::fs::read_dir(&workers)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect();
        sockets.sort();
        sockets
    }

    /// `method uri` on `socket`, for `script` (in the release), with `extra` params.
    async fn send(
        &self,
        socket: &Path,
        method: &str,
        uri: &str,
        script: &str,
        extra: &[(&str, &str)],
    ) -> Reply {
        let script = match script {
            "speedyspec-cron.php" => self.dir.path().join("hub/wp-content/cron").join(script),
            _ => self.release.join(script),
        }
        .display()
        .to_string();
        let query = uri.split_once('?').map_or("", |(_, q)| q);
        let mut params: Vec<(&str, &str)> = vec![
            ("REQUEST_METHOD", method),
            ("REQUEST_URI", uri),
            ("QUERY_STRING", query),
            ("SCRIPT_FILENAME", &script),
            ("SERVER_NAME", "hub.test"),
            ("HTTP_HOST", "hub.test"),
            ("CONTENT_LENGTH", "0"),
        ];
        params.extend_from_slice(extra);
        let params: Vec<(Vec<u8>, Vec<u8>)> = params
            .into_iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec()))
            .collect();
        let exchange = async {
            let body = futures_util::stream::empty::<std::io::Result<Bytes>>();
            let mut response = Client::request(socket, params, body).await.unwrap();
            let mut stdout = Vec::new();
            while let Some(event) = response.next().await {
                if let Event::Stdout(bytes) = event.unwrap() {
                    stdout.extend_from_slice(&bytes);
                }
            }
            stdout
        };
        let stdout = tokio::time::timeout(Duration::from_secs(60), exchange)
            .await
            .unwrap_or_else(|_| panic!("{method} {uri}: no answer within 60 s"));
        let raw = String::from_utf8_lossy(&stdout).into_owned();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw.as_str(), ""));
        let status = head
            .lines()
            .find_map(|line| line.strip_prefix("Status: "))
            .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
            .unwrap_or(200);
        Reply {
            status,
            body: body.to_owned(),
        }
    }

    async fn gate_changes(&self, socket: &Path, extra: &[(&str, &str)]) -> Reply {
        self.send(
            socket,
            "GET",
            "/ss-admin-api/v1/gate/changes?since=0",
            "index.php",
            extra,
        )
        .await
    }

    async fn migrate(&self, socket: &Path, extra: &[(&str, &str)]) -> Reply {
        self.send(
            socket,
            "POST",
            "/ss-admin-api/v1/migrate",
            "index.php",
            extra,
        )
        .await
    }

    async fn cron(&self, socket: &Path, extra: &[(&str, &str)]) -> Reply {
        self.send(
            socket,
            "GET",
            "/speedyspec-cron.php?budget=1",
            "speedyspec-cron.php",
            extra,
        )
        .await
    }
}

/// The server's own answers: what the lanes give, and what nobody else may get.
fn is_feed(reply: &Reply) -> bool {
    reply.status == 200 && reply.body.contains("\"cursor\"")
}

fn is_migrated(reply: &Reply) -> bool {
    reply.status == 200 && reply.body.contains("\"migrations\"")
}

fn is_cron(reply: &Reply) -> bool {
    reply.body.contains("\"cron\":\"ran\"")
}

#[tokio::test(flavor = "current_thread")]
async fn member_code_cannot_reach_the_servers_own_calls() {
    let front = Front::start().await;

    // The internal socket's lanes serve the server's own calls.
    let calls = [(LANE_PARAM, "calls"), ("REMOTE_ADDR", "")];
    let feed = front.gate_changes(&front.internal, &calls).await;
    assert!(
        is_feed(&feed),
        "the gate's feed on its lane: {feed:?}\n{}",
        front.log()
    );
    let migrated = front.migrate(&front.internal, &calls).await;
    assert!(is_migrated(&migrated), "migrate on its lane: {migrated:?}");
    let cron = front
        .cron(
            &front.internal,
            &[(LANE_PARAM, "cron"), ("REMOTE_ADDR", "")],
        )
        .await;
    assert!(is_cron(&cron), "cron on its lane: {cron:?}");

    // The main socket: an empty or missing address is a client's, and the lane param is stripped.
    for extra in [
        &[("REMOTE_ADDR", "")][..],
        &[][..],
        &[("REMOTE_ADDR", ""), (LANE_PARAM, "calls")][..],
    ] {
        let feed = front.gate_changes(&front.socket, extra).await;
        assert!(!is_feed(&feed), "{extra:?}: {feed:?}");
        let migrated = front.migrate(&front.socket, extra).await;
        assert!(!is_migrated(&migrated), "{extra:?}: {migrated:?}");
        assert_eq!(migrated.status, 404, "{extra:?}: {migrated:?}");
        let cron = front.cron(&front.socket, extra).await;
        assert!(!is_cron(&cron), "{extra:?}: {cron:?}");
        assert_eq!(cron.status, 404, "{extra:?}: {cron:?}");
    }

    // A hub or lane worker's own socket: refused before anything runs, whatever the request says.
    let workers = front.hub_worker_sockets();
    assert!(
        workers.len() >= 3,
        "the hub's and the lanes' workers: {workers:?}"
    );
    for worker in &workers {
        for extra in [&[("REMOTE_ADDR", "")][..], &[][..]] {
            for reply in [
                front.gate_changes(worker, extra).await,
                front.migrate(worker, extra).await,
                front.cron(worker, extra).await,
            ] {
                assert_eq!(reply.status, 403, "{worker:?} {extra:?}: {reply:?}");
                assert_eq!(reply.code(), "ss_front_hop_refused", "{reply:?}");
            }
        }
    }

    // And the lanes still serve after all that.
    let feed = front.gate_changes(&front.internal, &calls).await;
    assert!(is_feed(&feed), "the gate's feed on its lane: {feed:?}");
    let hub = front
        .send(
            &front.socket,
            "GET",
            "/wp-json/",
            "index.php",
            &[("REMOTE_ADDR", "203.0.113.9")],
        )
        .await;
    assert_ne!(hub.status, 403, "the hub still serves clients: {hub:?}");
}

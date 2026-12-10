//! The real `speedyspec-server` serving an `admin-api` PHP app, as `speedyspec-server/tests/support/{run,runtime}.rs`
//! start it.
//!
//! A test cannot depend on another package's binaries, so [`binaries`] builds `speedyspec-server` and
//! `speedyspec-php-runtime` once per test process into `target*/runtime-for-tests` (its own target directory, so the
//! build never waits on the `cargo test` that runs us), in the profile the tests run in.
//!
//! The app's release is a front controller that records which worker served each request and then runs
//! `tests/fixtures/admin-api.php`: WordPress's REST authentication step, then the parity crate's stand-in
//! (`speedyspec-admin-parity/fixtures/apps/admin-api`), a WordPress stand-in on the runtime's own REST server. Its manifest declares `php.live`, so `/wp-json/ss-admin-api/v1/live` takes WebSocket and WebTransport
//! upgrades. Nothing binds `Authentication` there, so every call answers signed out.

use std::io::{BufRead, BufReader};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use speedyspec_runtime_contract::live::SUBPROTOCOL;

/// How long the server may take to listen, and then to answer: a binary that fell out of the page cache can take
/// minutes to start on a slow disk. Only a failing start waits this long.
const START: Duration = Duration::from_secs(600);

/// The allowed admin origin (`SPEEDYSPEC_ADMIN_ORIGINS`).
pub const ADMIN_ORIGIN: &str = "https://admin.test";

/// The server and runtime binaries, built on first use.
pub struct Binaries {
    pub server: PathBuf,
    pub runtime: PathBuf,
}

/// Builds both binaries once per test process.
pub fn binaries() -> &'static Binaries {
    static BUILT: OnceLock<Binaries> = OnceLock::new();
    BUILT.get_or_init(build)
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn build() -> Binaries {
    let binaries = Binaries {
        server: cargo_build("speedyspec-server"),
        runtime: cargo_build("speedyspec-php-runtime"),
    };
    assert_eq!(
        binaries.server.parent(),
        binaries.runtime.parent(),
        "the server starts the runtime from next to itself"
    );
    // macOS scans a binary the first time it runs: do it here, before any test waits on a worker.
    let warmed = Command::new(&binaries.runtime)
        .arg("manifest")
        .output()
        .expect("running the runtime binary");
    assert!(warmed.status.success(), "the runtime's manifest failed");
    binaries
}

/// `target*/runtime-for-tests` beside the test binary: the directory `speedyspec-server`'s own tests build the
/// runtime into, so a runtime they built is reused.
fn target_dir() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .find(|dir| {
            dir.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("target"))
        })
        .expect("the test binary is under a target directory")
        .join("runtime-for-tests")
}

/// Builds `package`'s binary on its own (so its features are what a build of it alone gives) and returns its path.
fn cargo_build(package: &str) -> PathBuf {
    let mut command = Command::new(env!("CARGO"));
    command
        .args([
            "build",
            "-p",
            package,
            "--message-format=json-render-diagnostics",
        ])
        .arg("--manifest-path")
        .arg(workspace().join("Cargo.toml"))
        .arg("--target-dir")
        .arg(target_dir());
    // The latency run is `--release`: the server and the runtime it measures are too.
    if !cfg!(debug_assertions) {
        command.arg("--release");
    }
    let output = command.output().expect("running cargo");
    assert!(
        output.status.success(),
        "building {package} failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|message| message["target"]["name"] == package)
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .unwrap_or_else(|| panic!("cargo reported no {package} executable"))
}

/// How a test's server differs from the default.
pub struct Options {
    /// Workers in the app's pool (`min = max`).
    pub workers: usize,
    /// Record which worker served each request (`Server::requests`).
    pub record: bool,
    /// The release manifest declares `php.live` (the default; off only to watch the tests fail without it).
    pub live: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            workers: 1,
            record: true,
            live: true,
        }
    }
}

/// A running server: its plain TCP address (HTTP/1.1 and h2c), its QUIC address (HTTP/3 and WebTransport), and the CA
/// a client trusts. Killed when dropped.
pub struct Server {
    child: Child,
    log: Arc<Mutex<Vec<String>>>,
    pub tcp: SocketAddr,
    pub quic: SocketAddr,
    pub ca: PathBuf,
    dir: tempfile::TempDir,
}

/// One request the app served, as its front controller recorded it.
#[derive(Debug)]
pub struct Served {
    pub pid: u64,
    pub method: String,
    pub uri: String,
}

impl Server {
    pub fn start(options: Options) -> Server {
        let binaries = binaries();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let site = root.join("site");
        std::fs::create_dir_all(site.join("wp-content")).unwrap();
        let release = admin_release(root, &site, &options);
        let runtime = root.join("rt/1.0.0");
        std::fs::create_dir_all(&runtime).unwrap();
        std::os::unix::fs::symlink(&binaries.runtime, runtime.join("speedyspec-php-runtime"))
            .unwrap();
        let certs = certs(root);
        let config = format!(
            r#"mode = "immutable"
run_dir = "{run}"

[[listener]]
address = "127.0.0.1:0"

[[listener]]
address = "127.0.0.1:0"
tls = {{ cert = "{cert}", key = "{key}" }}
http3 = true

[app.server]
kind = "server"

[app.admin]
kind = "php"
path = "{release}"

[app.admin.php]
site_dir = "{site}"
workers = {{ min = {workers}, max = {workers} }}
env = {{ SPEEDYSPEC_APP_ROLE = "admin-api", SPEEDYSPEC_ADMIN_ORIGINS = "{origin}" }}

[app.rt]
kind = "runtime"
path = "{runtime}"

[[mount]]
path = "/"
app = "admin"
access = "public"
"#,
            run = root.join("run").display(),
            cert = certs.0.display(),
            key = certs.1.display(),
            release = release.display(),
            site = site.display(),
            workers = options.workers,
            origin = ADMIN_ORIGIN,
            runtime = runtime.display(),
        );
        let config_path = root.join("server.toml");
        std::fs::write(&config_path, config).unwrap();

        let mut child = Command::new(&binaries.server)
            .arg("run")
            .arg("--config")
            .arg(&config_path)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = child.stderr.take().unwrap();
        let (tx, lines) = mpsc::channel();
        let log: Arc<Mutex<Vec<String>>> = Arc::default();
        let all = log.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                all.lock().unwrap().push(line.clone());
                let _ = tx.send(line);
            }
        });
        let listening = listening(&lines, 3, &log);
        let quic = listening
            .iter()
            .find(|(protocol, _)| protocol == "udp")
            .expect("a QUIC listener")
            .1;
        // The TLS listener shares the QUIC listener's port; the plain one has its own.
        let tcp = listening
            .iter()
            .find(|(protocol, address)| protocol == "tcp" && address.port() != quic.port())
            .expect("a plain TCP listener")
            .1;
        let server = Server {
            child,
            log,
            tcp,
            quic,
            ca: certs.2,
            dir,
        };
        server.wait_ready();
        server
    }

    /// Waits until the app answers a REST request (its first worker is slow on a cold disk).
    fn wait_ready(&self) {
        let deadline = Instant::now() + START;
        loop {
            if let Ok(status) = plain_status(self.tcp, &super::ready_path())
                && status == 200
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the app never answered: {:?}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// Every request the app served, in order.
    pub fn requests(&self) -> Vec<Served> {
        std::fs::read_to_string(self.dir.path().join("site/requests"))
            .unwrap_or_default()
            .lines()
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).unwrap();
                Served {
                    pid: value["pid"].as_u64().unwrap(),
                    method: value["method"].as_str().unwrap().to_owned(),
                    uri: value["uri"].as_str().unwrap().to_owned(),
                }
            })
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Waits for `count` `listening` events: (protocol, address).
fn listening(
    lines: &mpsc::Receiver<String>,
    count: usize,
    log: &Arc<Mutex<Vec<String>>>,
) -> Vec<(String, SocketAddr)> {
    let deadline = Instant::now() + START;
    let mut found = Vec::new();
    while found.len() < count {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = lines
            .recv_timeout(left)
            .unwrap_or_else(|_| panic!("no listening lines: {:?}", log.lock().unwrap()));
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
            && value["event"] == "listening"
        {
            found.push((
                value["protocol"].as_str().unwrap().to_owned(),
                value["address"].as_str().unwrap().parse().unwrap(),
            ));
        }
    }
    found
}

/// The status of a blocking HTTP/1.1 GET on a fresh connection.
fn plain_status(addr: SocketAddr, path: &str) -> std::io::Result<u16> {
    use std::io::{Read, Write};

    let mut stream = std::net::TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(60)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw)?;
    Ok(raw
        .split_whitespace()
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or(0))
}

/// The admin API release: `speedyspec-release.json` and an `index.php` that records the serving worker's PID, then
/// runs `tests/fixtures/admin-api.php` (WordPress's REST authentication step, then the parity stand-in).
fn admin_release(root: &Path, site: &Path, options: &Options) -> PathBuf {
    let release = root.join("admin");
    std::fs::create_dir_all(&release).unwrap();
    let front = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/admin-api.php")
        .canonicalize()
        .expect("the front controller fixture");
    let record = if options.record {
        format!(
            "file_put_contents( {log:?}, json_encode( array( 'pid' => getmypid(), 'method' => $_SERVER['REQUEST_METHOD'], 'uri' => $_SERVER['REQUEST_URI'] ) ) . \"\\n\", FILE_APPEND | LOCK_EX );\n",
            log = site.join("requests").display().to_string(),
        )
    } else {
        String::new()
    };
    std::fs::write(
        release.join("index.php"),
        format!(
            "<?php\n{record}require {front:?};\n",
            front = front.display().to_string()
        ),
    )
    .unwrap();
    let mut php = serde_json::json!({});
    if options.live {
        php["live"] = serde_json::json!({ "protocols": [SUBPROTOCOL] });
    }
    // `php.live` needs a server that reads it (ruling L8): the manifest is `deny_unknown_fields` everywhere.
    let manifest = serde_json::json!({
        "app": "admin",
        "version": "1.0.0",
        "kind": "php",
        "requires": { "server": ">=0.4.5" },
        "php": php,
    });
    std::fs::write(
        release.join("speedyspec-release.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    release
}

/// A throwaway CA and a leaf for `localhost` signed by it: (cert, key, CA).
fn certs(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair, KeyUsagePurpose};

    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let leaf_key = KeyPair::generate().unwrap();
    let leaf_params =
        CertificateParams::new(vec!["localhost".to_owned(), "127.0.0.1".to_owned()]).unwrap();
    let leaf_cert = leaf_params.signed_by(&leaf_key, &issuer).unwrap();
    let (ca, cert, key) = (
        root.join("ca.pem"),
        root.join("cert.pem"),
        root.join("key.pem"),
    );
    std::fs::write(&ca, ca_cert.pem()).unwrap();
    std::fs::write(&cert, leaf_cert.pem()).unwrap();
    std::fs::write(&key, leaf_key.serialize_pem()).unwrap();
    (cert, key, ca)
}

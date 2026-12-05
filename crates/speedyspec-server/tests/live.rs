//! Live mounts end to end: the real binary, real PHP workers, and the fixture app in tests/fixtures/live-app, whose
//! release declares `php.live` (see docs/live-mounts.md).

mod support;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use support::run::{Running, start};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A temp directory with the live app mounted at `/` and its site directory.
struct Setup {
    dir: tempfile::TempDir,
}

impl Setup {
    /// The lines the fixture app wrote for each request it served.
    #[allow(dead_code)]
    fn requests(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.dir.path().join("site/wp-content/requests"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

/// Serves the live app at `/`, with `extra` appended to the config.
fn serve(extra: &str) -> (Setup, Running, SocketAddr) {
    support::runtime::binary();
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(site.join("wp-content")).unwrap();
    let toml = format!(
        r#"mode = "immutable"
run_dir = "{run}"

[[listener]]
address = "127.0.0.1:0"

[app.server]
kind = "server"

[app.live]
kind = "php"
path = "{app}"

[app.live.php]
site_dir = "{site}"

[app.rt]
kind = "runtime"
path = "{runtime}"

[[mount]]
path = "/"
app = "live"
{extra}
"#,
        runtime = support::runtime::release(
            &dir.path().join("rt"),
            "1.0.0",
            support::runtime::Workers::Real
        )
        .display(),
        run = dir.path().join("run").display(),
        app = fixture("live-app").display(),
        site = site.display(),
    );
    let config = dir.path().join("server.toml");
    std::fs::write(&config, toml).unwrap();
    let mut server = start(&config);
    let addr = server.address();
    (Setup { dir }, server, addr)
}

#[test]
fn a_live_app_serves_plain_requests() {
    let (_setup, _server, addr) = serve("[live]\nmax_in_flight = 2\n");
    let response = reqwest::blocking::get(format!("http://{addr}/")).unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(response.text().unwrap(), "live app");
}

//! The runtime binary's own commands.

use std::process::Command;

use speedyspec_runtime_contract::RuntimeManifest;

const BIN: &str = env!("CARGO_BIN_EXE_speedyspec-php-runtime");

#[test]
fn manifest_prints_contract_majors() {
    let output = Command::new(BIN).arg("manifest").output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let manifest: RuntimeManifest = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(manifest.contracts, vec![1]);
    assert_eq!(manifest.version.to_string(), env!("CARGO_PKG_VERSION"));
    assert!(manifest.php.starts_with("8.5."), "{}", manifest.php);
}

#[test]
fn worker_refuses_another_major() {
    let spec = serde_json::json!({
        "contract": 9, "app": "a", "socket": "/nonexistent/s.sock", "release_dir": "/", "site_dir": null,
        "ini": {}, "bindings": [], "env": []
    });
    let output = Command::new(BIN)
        .args(["worker", "--spec", &spec.to_string()])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("contract 9"));
}

mod support;

use speedyspec_runtime_contract::WorkerReport;

/// The worker's report for the request: the stderr record that decodes as one.
fn report(answer: &support::Answer) -> WorkerReport {
    answer
        .stderr
        .iter()
        .find_map(|record| WorkerReport::decode(record))
        .expect("a worker report")
}

#[tokio::test(flavor = "current_thread")]
async fn reported_wake_reaches_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        "<?php \\SpeedySpec\\Runtime\\report_next_wake(1234); echo 'ok';",
    );
    let mut worker = support::spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(answer.body(), "ok", "{}", answer.stdout);
    assert_eq!(report(&answer).next_cron, Some(1234));
}

#[tokio::test(flavor = "current_thread")]
async fn untouched_request_reports_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        "<?php if (isset($_GET['wake'])) { \\SpeedySpec\\Runtime\\report_next_wake(99); } echo 'ok';",
    );
    let mut worker = support::spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let first = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(report(&first).next_cron, None);
}

#[tokio::test(flavor = "current_thread")]
async fn earliest_wake_wins() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        "<?php \\SpeedySpec\\Runtime\\report_next_wake(500); \\SpeedySpec\\Runtime\\report_next_wake(300);
         \\SpeedySpec\\Runtime\\report_next_wake(900); \\SpeedySpec\\Runtime\\report_next_wake(-5); echo 'ok';",
    );
    let mut worker = support::spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let answer = worker.get(&app.join("index.php"), "/").await;
    // A time in the past means now: 0.
    assert_eq!(report(&answer).next_cron, Some(0));
    // The next request starts with an empty slot.
    let again = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(report(&again).next_cron, Some(0));
}

#[tokio::test(flavor = "current_thread")]
async fn a_wake_never_leaks_into_the_next_request() {
    let dir = tempfile::tempdir().unwrap();
    let app = support::release(
        dir.path(),
        "app",
        "<?php \\SpeedySpec\\Runtime\\report_next_wake(99); echo 'woke';",
    );
    std::fs::write(app.join("plain.php"), "<?php echo 'plain';").unwrap();
    let mut worker = support::spawn(dir.path(), &app, None, &[]);
    worker.ready().await;
    let woke = worker.get(&app.join("index.php"), "/").await;
    assert_eq!(report(&woke).next_cron, Some(99));
    let plain = worker.get(&app.join("plain.php"), "/plain.php").await;
    assert_eq!(plain.body(), "plain", "{}", plain.stdout);
    assert_eq!(report(&plain).next_cron, None);
}

/// The pid of a process that has exited (and been reaped), so no parent of anything.
fn a_gone_pid() -> u32 {
    let mut child = Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

/// Runs `subcommand --spec-stdin` named as started by a process that is already gone, as when the server or a front
/// dies while its child boots: the child must exit at once rather than live on as init's child.
fn exits_when_started_by_a_gone_parent(subcommand: &str) {
    use std::io::Write;
    let dir = tempfile::Builder::new()
        .prefix("ssp")
        .tempdir_in("/tmp")
        .unwrap();
    let spec = serde_json::json!({
        "contract": 1, "app": "orphan", "socket": dir.path().join("s.sock"), "release_dir": dir.path(),
        "site_dir": null, "ini": {}, "bindings": [], "env": [["SPEEDYSPEC_PARENT_PID", "1"]]
    });
    let mut child = Command::new(BIN)
        .args([subcommand, "--spec-stdin"])
        .env("SPEEDYSPEC_PARENT_PID", a_gone_pid().to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() > deadline {
            child.kill().ok();
            child.wait().ok();
            panic!("{subcommand} outlived the parent that started it");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(status.success(), "{subcommand}: {status}");
}

#[test]
fn a_worker_whose_starter_is_gone_exits() {
    exits_when_started_by_a_gone_parent("worker");
}

#[test]
fn a_front_whose_starter_is_gone_exits() {
    exits_when_started_by_a_gone_parent("front");
}

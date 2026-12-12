//! speedyspec-server's door into the front: the internal socket (`SPEEDYSPEC_FRONT_INTERNAL_LISTEN`), whose calls go
//! to reserved hub workers per lane; the after-request reports the front reads and passes on; and the drain the
//! server starts when it retires a release. `echo_worker` stands in for the PHP worker.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bytes::Bytes;
use speedyspec_fastcgi::{Client, Event};
use speedyspec_front_wire::hop::INTERNAL_TAG_PARAM;
use speedyspec_front_wire::server::{INTERNAL_KEY_ENV, LANE_PARAM};
use speedyspec_php_front::{FrontSettings, InternalSigner, run_front_until};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerReport, WorkerSpec};

/// The `echo_worker` test binary, built beside this one.
fn echo_worker() -> PathBuf {
    let deps = std::env::current_exe()
        .expect("the test binary")
        .parent()
        .expect("its directory")
        .to_path_buf();
    std::fs::read_dir(&deps)
        .expect("the deps directory")
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("echo_worker-") && !name.contains('.')
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .map(|entry| entry.path())
        .expect("echo_worker is built: run `cargo test -p speedyspec-php-front`")
}

/// A front with a main socket and, when `internal` is set, an internal one, in a fresh private directory.
struct Front {
    dir: tempfile::TempDir,
    socket: PathBuf,
    internal: PathBuf,
    /// How the test, standing in for speedyspec-server, tags its calls on the internal socket.
    signer: Option<InternalSigner>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Front {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}

async fn wait_for(socket: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Client::get_values(socket, &["FCGI_MPXS_CONNS"])
        .await
        .is_err()
    {
        assert!(Instant::now() < deadline, "the front did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn start(internal: bool, env: &[(&str, &str)]) -> Front {
    let dir = tempfile::Builder::new()
        .prefix("ssi")
        .tempdir_in("/tmp")
        .expect("a temporary directory");
    let socket = dir.path().join("f.sock");
    let internal_socket = dir.path().join("i.sock");
    let mut env: Vec<(String, String)> = env
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    let mut signer = None;
    if internal {
        env.push((
            "SPEEDYSPEC_FRONT_INTERNAL_LISTEN".into(),
            format!("unix:{}", internal_socket.display()),
        ));
        let (made, key) = InternalSigner::generate().expect("a key");
        env.push((INTERNAL_KEY_ENV.into(), key.to_string()));
        signer = Some(made);
    }
    let spec = WorkerSpec {
        contract: CONTRACT_MAJOR,
        app: "hub".into(),
        socket: socket.clone(),
        release_dir: dir.path().to_path_buf(),
        site_dir: None,
        ini: BTreeMap::new(),
        bindings: Vec::new(),
        env: env.clone(),
    };
    let settings = FrontSettings::from_env(&env).expect("valid settings");
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        run_front_until(spec, settings, echo_worker(), None, async {
            let _ = stopped.await;
        })
        .await
        .expect("the front runs");
    });
    wait_for(&socket).await;
    if internal {
        wait_for(&internal_socket).await;
    }
    Front {
        dir,
        socket,
        internal: internal_socket,
        signer,
        stop: Some(stop),
        task: Some(task),
    }
}

/// One request's answer: the echo's JSON line, and its stderr records.
struct Answer {
    echo: serde_json::Value,
    stderr: Vec<Vec<u8>>,
}

impl Answer {
    /// The socket file of the worker that answered (`hub-0.sock`, `probe-1.sock`).
    fn worker(&self) -> String {
        self.echo["socket"]
            .as_str()
            .expect("the socket")
            .to_string()
    }

    fn pid(&self) -> u64 {
        self.echo["pid"].as_u64().expect("the pid")
    }

    fn has_param(&self, name: &str) -> bool {
        self.echo["params"]
            .as_array()
            .expect("params")
            .iter()
            .any(|pair| pair[0] == name)
    }

    fn reports(&self) -> Vec<WorkerReport> {
        self.stderr
            .iter()
            .filter_map(|record| WorkerReport::decode(record))
            .collect()
    }
}

/// A request's params: a GET of `/wp-json/`, then `params`.
fn request(params: &[(&str, &str)]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut all: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"REQUEST_METHOD".to_vec(), b"GET".to_vec()),
        (b"REQUEST_URI".to_vec(), b"/wp-json/".to_vec()),
    ];
    all.extend(
        params
            .iter()
            .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())),
    );
    all
}

async fn send(socket: &Path, params: &[(&str, &str)]) -> Answer {
    answer_of(&exchange(socket, request(params)).await)
}

impl Front {
    /// One of the server's own calls: `params`, tagged as speedyspec-server tags them.
    fn tagged(&self, params: &[(&str, &str)]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut all = request(params);
        self.signer
            .as_ref()
            .expect("an internal socket")
            .tag_bytes(&mut all);
        all
    }

    /// [`Front::tagged`], sent on the internal socket.
    async fn call(&self, params: &[(&str, &str)]) -> Answer {
        answer_of(&exchange(&self.internal, self.tagged(params)).await)
    }
}

/// The whole CGI answer to `params` on `socket`, and its stderr records.
async fn exchange(socket: &Path, all: Vec<(Vec<u8>, Vec<u8>)>) -> (String, Vec<Vec<u8>>) {
    let no_body: Vec<std::io::Result<Bytes>> = Vec::new();
    let mut response = Client::request(socket, all, futures_util::stream::iter(no_body))
        .await
        .expect("the front accepts the request");
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    while let Some(event) = response.next().await {
        match event.expect("an event") {
            Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
            Event::Stderr(bytes) => stderr.push(bytes.to_vec()),
            Event::End(_) => break,
        }
    }
    (String::from_utf8(stdout).expect("UTF-8"), stderr)
}

fn answer_of((text, stderr): &(String, Vec<Vec<u8>>)) -> Answer {
    let (_, body) = text.split_once("\r\n\r\n").expect("a CGI answer");
    let echo = serde_json::from_str(body.lines().next().expect("the echo line"))
        .unwrap_or_else(|_| panic!("an echo: {text}"));
    Answer {
        echo,
        stderr: stderr.clone(),
    }
}

/// Whether `text` is the front's refusal of an untagged internal call, and no worker's answer.
fn refused((text, _): &(String, Vec<Vec<u8>>)) -> bool {
    text.starts_with("Status: 403")
        && text.contains("ss_front_internal_refused")
        && !text.contains("\"pid\"")
}

#[tokio::test]
async fn each_internal_call_goes_to_its_lanes_reserved_worker() {
    let front = start(true, &[("SPEEDYSPEC_FRONT_HUB_MAX", "1")]).await;
    for (lane, prefix) in [("probe", "probe-"), ("calls", "calls-"), ("cron", "cron-")] {
        let answer = front.call(&[(LANE_PARAM, lane)]).await;
        assert!(
            answer.worker().starts_with(prefix),
            "{lane}: {}",
            answer.worker()
        );
        assert!(
            !answer.has_param(LANE_PARAM),
            "the lane param is the front's"
        );
    }
    let unnamed = front.call(&[]).await;
    assert!(
        unnamed.worker().starts_with("calls-"),
        "{}",
        unnamed.worker()
    );
}

#[tokio::test]
async fn a_client_of_the_main_socket_cannot_name_a_lane() {
    let front = start(true, &[]).await;
    let answer = send(&front.socket, &[(LANE_PARAM, "probe")]).await;
    assert!(answer.worker().starts_with("hub-"), "{}", answer.worker());
    assert!(
        !answer.has_param(LANE_PARAM),
        "a client's lane param is stripped"
    );
}

#[tokio::test]
async fn a_busy_hub_never_starves_a_probe() {
    let front = start(true, &[("SPEEDYSPEC_FRONT_HUB_MAX", "1")]).await;
    let socket = front.socket.clone();
    let busy = tokio::spawn(async move { send(&socket, &[("ECHO_SLEEP_MS", "1500")]).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let started = Instant::now();
    let probe = front.call(&[(LANE_PARAM, "probe")]).await;
    assert!(
        started.elapsed() < Duration::from_millis(1000),
        "the probe waited for the hub ({:?})",
        started.elapsed()
    );
    assert!(probe.worker().starts_with("probe-"));
    busy.await.unwrap();
}

#[tokio::test]
async fn the_internal_socket_is_private_and_absent_unless_set() {
    use std::os::unix::fs::PermissionsExt;
    let front = start(true, &[]).await;
    let mode = std::fs::metadata(&front.internal)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);

    let plain = start(false, &[]).await;
    assert!(!plain.internal.exists(), "no internal socket unless set");
    let workers: Vec<String> = std::fs::read_dir(plain.dir.path().join("f.sock.workers"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        workers.iter().all(|name| name.starts_with("hub-")),
        "no reserved worker runs without an internal socket: {workers:?}"
    );
}

#[tokio::test]
async fn a_hub_workers_report_goes_on_to_the_client_on_either_socket() {
    let front = start(true, &[]).await;
    let report = (
        "ECHO_REPORT",
        "memory=10 requests=1 poisoned=0 next_cron=4242",
    );
    for answer in [
        send(&front.socket, &[report]).await,
        front.call(&[report]).await,
    ] {
        let reports = answer.reports();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].next_cron, Some(4242));
        assert_eq!(reports[0].memory, 10);
    }
}

#[tokio::test]
async fn a_worker_past_memory_limit_is_replaced() {
    let front = start(
        true,
        &[
            ("SPEEDYSPEC_FRONT_HUB_MAX", "1"),
            ("SPEEDYSPEC_FRONT_MEMORY_LIMIT", "1000"),
        ],
    )
    .await;
    for internal in [false, true] {
        let send = async |params: &[(&str, &str)]| match internal {
            false => send(&front.socket, params).await,
            true => front.call(params).await,
        };
        let under = send(&[("ECHO_REPORT", "memory=999 requests=1 poisoned=0")]).await;
        let kept = send(&[("ECHO_REPORT", "memory=5000 requests=2 poisoned=0")]).await;
        assert_eq!(
            under.pid(),
            kept.pid(),
            "under the limit, the worker is kept"
        );
        let after = send(&[]).await;
        assert_ne!(kept.pid(), after.pid(), "past the limit, it is replaced");
    }
}

#[tokio::test]
async fn a_poisoned_worker_is_replaced() {
    let front = start(true, &[("SPEEDYSPEC_FRONT_HUB_MAX", "1")]).await;
    let one = send(
        &front.socket,
        &[("ECHO_REPORT", "memory=1 requests=1 poisoned=1")],
    )
    .await;
    let two = send(&front.socket, &[]).await;
    assert_ne!(one.pid(), two.pid());
}

#[tokio::test]
async fn a_drain_finishes_open_requests_then_stops_accepting() {
    let mut front = start(true, &[("SPEEDYSPEC_FRONT_HUB_MAX", "1")]).await;
    let socket = front.socket.clone();
    let slow = tokio::spawn(async move { send(&socket, &[("ECHO_SLEEP_MS", "800")]).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    front.stop.take().unwrap().send(()).unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(5), slow)
        .await
        .expect("the open request finishes")
        .unwrap();
    assert!(answer.worker().starts_with("hub-"));
    tokio::time::timeout(Duration::from_secs(5), front.task.take().unwrap())
        .await
        .expect("the front returns once drained")
        .expect("the front ran to its end");
    assert!(!front.socket.exists(), "the main socket is gone");
    assert!(!front.internal.exists(), "the internal socket is gone");
    assert!(
        !front.dir.path().join("f.sock.workers").exists(),
        "the workers' directory is gone"
    );
}

impl Answer {
    /// The values of param `name` the worker received.
    fn params_named(&self, name: &str) -> Vec<String> {
        self.echo["params"]
            .as_array()
            .expect("params")
            .iter()
            .filter(|pair| pair[0] == name)
            .map(|pair| pair[1].as_str().unwrap_or_default().to_owned())
            .collect()
    }
}

/// An empty `REMOTE_ADDR` is how the hub knows speedyspec-server's own calls (the gate's feed, migrations, cron): only
/// the internal socket may carry one. On the main socket a missing or empty address becomes `0.0.0.0`.
#[tokio::test]
async fn only_the_internal_socket_carries_an_empty_remote_addr() {
    let front = start(true, &[]).await;
    for sent in [&[("REMOTE_ADDR", "")][..], &[][..]] {
        let answer = send(&front.socket, sent).await;
        assert_eq!(answer.params_named("REMOTE_ADDR"), ["0.0.0.0"], "{sent:?}");
    }
    let answer = send(&front.socket, &[("REMOTE_ADDR", "203.0.113.9")]).await;
    assert_eq!(answer.params_named("REMOTE_ADDR"), ["203.0.113.9"]);
    let answer = front
        .call(&[(LANE_PARAM, "calls"), ("REMOTE_ADDR", "")])
        .await;
    assert_eq!(answer.params_named("REMOTE_ADDR"), [""]);
}

/// Same-user code can open the internal socket: without speedyspec-server's tag it reaches no lane, no worker and no
/// empty `REMOTE_ADDR`.
#[tokio::test]
async fn an_untagged_internal_call_reaches_no_lane() {
    let front = start(true, &[]).await;
    for lane in ["probe", "calls", "cron", "other"] {
        for extra in [&[][..], &[("REMOTE_ADDR", "")][..]] {
            let mut params = vec![(LANE_PARAM, lane)];
            params.extend_from_slice(extra);
            let answer = exchange(&front.internal, request(&params)).await;
            assert!(refused(&answer), "{lane} {extra:?}: {}", answer.0);
        }
    }
    let unnamed = exchange(&front.internal, request(&[])).await;
    assert!(refused(&unnamed), "{}", unnamed.0);
    for forged in [
        "1.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "garbage",
        "",
    ] {
        let answer = exchange(
            &front.internal,
            request(&[(LANE_PARAM, "calls"), (INTERNAL_TAG_PARAM, forged)]),
        )
        .await;
        assert!(refused(&answer), "{forged}: {}", answer.0);
    }
    // The server's own call still goes through.
    assert!(
        front
            .call(&[(LANE_PARAM, "calls")])
            .await
            .worker()
            .starts_with("calls-")
    );
}

#[tokio::test]
async fn a_replayed_or_altered_tag_is_refused() {
    let front = start(true, &[]).await;
    let tagged = front.tagged(&[(LANE_PARAM, "calls"), ("REMOTE_ADDR", "")]);
    let first = exchange(&front.internal, tagged.clone()).await;
    assert!(answer_of(&first).worker().starts_with("calls-"));
    let replayed = exchange(&front.internal, tagged.clone()).await;
    assert!(refused(&replayed), "{}", replayed.0);

    // The tag binds the lane and every param: moving it to another lane, or adding a param, breaks it.
    let fresh = front.tagged(&[(LANE_PARAM, "calls")]);
    let mut moved = fresh.clone();
    moved[2].1 = b"cron".to_vec();
    assert!(refused(&exchange(&front.internal, moved).await));
    let mut added = fresh.clone();
    added.insert(0, (b"HTTP_X".to_vec(), b"1".to_vec()));
    assert!(refused(&exchange(&front.internal, added).await));
    // Two tags: refused, whatever they are.
    let mut twice = fresh.clone();
    twice.push(fresh.last().unwrap().clone());
    assert!(refused(&exchange(&front.internal, twice).await));
    // A tag under another front's key: refused.
    let (other, _) = InternalSigner::generate().unwrap();
    let mut foreign = request(&[(LANE_PARAM, "calls")]);
    other.tag_bytes(&mut foreign);
    assert!(refused(&exchange(&front.internal, foreign).await));
    // The untouched call still goes through once: the refusals above remembered nothing.
    assert!(
        answer_of(&exchange(&front.internal, fresh).await)
            .worker()
            .starts_with("calls-")
    );
}

/// The server's calls run concurrently: a call tagged earlier may arrive after a later one.
#[tokio::test]
async fn calls_tagged_in_one_order_may_arrive_in_another() {
    let front = start(true, &[]).await;
    let early = front.tagged(&[(LANE_PARAM, "probe")]);
    let late = front.tagged(&[(LANE_PARAM, "probe")]);
    assert!(
        answer_of(&exchange(&front.internal, late).await)
            .worker()
            .starts_with("probe-")
    );
    assert!(
        answer_of(&exchange(&front.internal, early.clone()).await)
            .worker()
            .starts_with("probe-")
    );
    assert!(refused(&exchange(&front.internal, early).await));
}

/// The internal key is the server's and the front's alone: no worker's environment carries it, and the tag is gone
/// before a worker sees the params.
#[tokio::test]
async fn no_worker_gets_the_internal_key_or_the_tag() {
    let front = start(true, &[("SPEEDYSPEC_FRONT_HUB_MAX", "1")]).await;
    let mut answers = vec![send(&front.socket, &[]).await];
    for lane in ["probe", "calls", "cron"] {
        answers.push(front.call(&[(LANE_PARAM, lane)]).await);
    }
    for answer in answers {
        let env = answer.echo["env"].as_array().expect("env");
        assert!(
            env.iter().all(|pair| pair[0] != INTERNAL_KEY_ENV),
            "{}: the internal key reached a worker",
            answer.worker()
        );
        assert!(!answer.has_param(INTERNAL_TAG_PARAM), "{}", answer.worker());
    }
}

/// A client of the main socket that sends a tag gets it stripped: the tag is the internal socket's alone.
#[tokio::test]
async fn the_main_socket_strips_a_tag() {
    let front = start(true, &[]).await;
    let mut tagged = front.tagged(&[]);
    tagged.retain(|(name, _)| name.as_slice() != LANE_PARAM.as_bytes());
    let answer = answer_of(&exchange(&front.socket, tagged).await);
    assert!(answer.worker().starts_with("hub-"));
    assert!(!answer.has_param(INTERNAL_TAG_PARAM));
}

/// An internal socket without a key would serve anyone who opens it: the front refuses to start.
#[tokio::test]
async fn an_internal_socket_without_a_key_does_not_start() {
    let dir = tempfile::Builder::new()
        .prefix("ssi")
        .tempdir_in("/tmp")
        .unwrap();
    let env = vec![(
        "SPEEDYSPEC_FRONT_INTERNAL_LISTEN".to_string(),
        format!("unix:{}", dir.path().join("i.sock").display()),
    )];
    let spec = WorkerSpec {
        contract: CONTRACT_MAJOR,
        app: "hub".into(),
        socket: dir.path().join("f.sock"),
        release_dir: dir.path().to_path_buf(),
        site_dir: None,
        ini: BTreeMap::new(),
        bindings: Vec::new(),
        env: env.clone(),
    };
    let settings = FrontSettings::from_env(&env).unwrap();
    let err = tokio::time::timeout(
        Duration::from_secs(10),
        run_front_until(spec, settings, echo_worker(), None, std::future::pending()),
    )
    .await
    .expect("the front gives up at once")
    .expect_err("no internal socket without a key");
    assert!(err.to_string().contains(INTERNAL_KEY_ENV), "{err}");
    assert!(!dir.path().join("i.sock").exists());
}

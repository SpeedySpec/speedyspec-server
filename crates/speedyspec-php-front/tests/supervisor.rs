//! The `PoolSupervisor` (an Object Pool per installation) and the front's member routing, with `echo_worker` standing
//! in for the PHP worker and a fake `MemberDirectory` standing in for the hub's admit (`tests/admit.rs` drives the
//! hub's own).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::future::BoxFuture;
use speedyspec_admin_members_contracts::{Access, DatabaseConnection, InstallationId};
use speedyspec_fastcgi::{Client, Event};
use speedyspec_php_front::{
    Admission, AdmitRequest, Fate, FrontError, FrontSettings, HubAnswer, Lease, MemberAdmission,
    MemberDirectory, MemberLaunch, PoolKey, PoolSupervisor, run_front_with,
};
use speedyspec_runtime_contract::{CONTRACT_MAJOR, WorkerSpec};
use speedyspec_secrets_contracts::Secret;
use zeroize::Zeroizing;

const HUB: &str = "0d6f1e2a-3b4c-4d5e-8f60-718293a4b5c6";
const PASSWORD_PREFIX: &str = "pw-of-";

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

/// The n-th test installation id.
fn installation(n: u32) -> InstallationId {
    InstallationId::parse(&format!("{n:08x}-55a4-4a7e-9c1e-1f2d3c4b5a69")).unwrap()
}

/// A directory for sockets (short, under /tmp) and an installations root with `members` member directories.
struct Place {
    dir: tempfile::TempDir,
    root: tempfile::TempDir,
}

impl Place {
    fn new(members: u32) -> Place {
        let dir = tempfile::Builder::new()
            .prefix("sss")
            .tempdir_in("/tmp")
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        for n in 1..=members {
            std::fs::create_dir_all(
                root.path()
                    .join(installation(n).as_str())
                    .join("wp-content"),
            )
            .unwrap();
        }
        Place { dir, root }
    }

    /// Makes member `n`'s echo worker exit as it boots, writing a line to `echo-boots` each time it is started.
    fn exit_at_boot(&self, n: u32) {
        std::fs::write(self.site(n).join("echo-exit-at-boot"), b"").unwrap();
    }

    fn site(&self, n: u32) -> PathBuf {
        self.root.path().join(installation(n).as_str())
    }

    fn boots(&self, n: u32) -> usize {
        std::fs::read_to_string(self.site(n).join("echo-boots"))
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }

    fn env(&self, extra: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut env = vec![
            ("SPEEDYSPEC_INSTALLATION_ID".to_string(), HUB.to_string()),
            (
                "SPEEDYSPEC_INSTALLATIONS_ROOT".to_string(),
                self.root.path().display().to_string(),
            ),
        ];
        env.extend(
            extra
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string())),
        );
        env
    }

    fn hub_spec(&self, env: Vec<(String, String)>) -> WorkerSpec {
        WorkerSpec {
            contract: CONTRACT_MAJOR,
            app: "hub".into(),
            socket: self.dir.path().join("front.sock"),
            release_dir: self.dir.path().to_path_buf(),
            site_dir: None,
            ini: BTreeMap::new(),
            bindings: Vec::new(),
            env,
        }
    }

    async fn supervisor(&self, extra: &[(&str, &str)]) -> PoolSupervisor {
        let env = self.env(extra);
        let settings = FrontSettings::from_env(&env).unwrap();
        let workers = self.dir.path().join("w");
        std::fs::create_dir(&workers).unwrap();
        PoolSupervisor::start(self.hub_spec(env), settings, echo_worker(), workers)
            .await
            .expect("the supervisor starts")
    }
}

fn launch(n: u32, revision: u64) -> MemberLaunch {
    MemberLaunch {
        installation: installation(n),
        revision,
        database: DatabaseConnection {
            host: "db".into(),
            database: format!("member{n}"),
            user: "member".into(),
            table_prefix: "wp_".into(),
            charset: None,
            collate: None,
            access: Access::ReadWrite,
        },
        password: Secret::new(
            Zeroizing::new(format!("{PASSWORD_PREFIX}{n}").into_bytes()),
            "0123456789abcdef".into(),
        ),
        network: None,
        home: format!("https://m{n}.example"),
        site_url: format!("https://m{n}.example"),
    }
}

/// Member site `n` is installation `n`, at the revision set for it.
#[derive(Default)]
struct FakeDirectory {
    revisions: Mutex<HashMap<u64, u64>>,
    admits: AtomicUsize,
    launches: AtomicUsize,
    /// Launches answer one revision older than admitted.
    stale_launches: AtomicBool,
    /// Launches fail with an adapter message carrying the member's password.
    failing_launches: AtomicBool,
}

impl FakeDirectory {
    fn with(sites: &[u64]) -> Arc<FakeDirectory> {
        let directory = FakeDirectory::default();
        for site in sites {
            directory.revisions.lock().unwrap().insert(*site, 1);
        }
        Arc::new(directory)
    }
}

impl MemberDirectory for FakeDirectory {
    fn admit<'a>(
        &'a self,
        request: &'a AdmitRequest,
    ) -> BoxFuture<'a, Result<Admission, FrontError>> {
        self.admits.fetch_add(1, Ordering::SeqCst);
        let site = request.site;
        let revision = self.revisions.lock().unwrap().get(&site).copied();
        Box::pin(async move {
            Ok(match revision {
                Some(revision) => Admission::Database(MemberAdmission {
                    installation: installation(u32::try_from(site).unwrap()),
                    revision,
                    assertion: "an-assertion".into(),
                    admin_base: None,
                    hub_rest_origin: None,
                    hub_user: 1,
                    cors: Vec::new(),
                }),
                None => Admission::Answered(HubAnswer::new(
                    b"Status: 404 Not Found\r\nContent-Type: application/json\r\n\r\n{\"code\":\"ss_admin_member_not_found\"}"
                        .to_vec(),
                )),
            })
        })
    }

    fn launch<'a>(
        &'a self,
        request: &'a AdmitRequest,
    ) -> BoxFuture<'a, Result<MemberLaunch, FrontError>> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let site = request.site;
        let mut revision = self.revisions.lock().unwrap()[&site];
        if self.stale_launches.load(Ordering::SeqCst) {
            revision -= 1;
        }
        let failing = self.failing_launches.load(Ordering::SeqCst);
        Box::pin(async move {
            if failing {
                return Err(FrontError::Member(format!(
                    "the hub said no for {PASSWORD_PREFIX}{site}"
                )));
            }
            Ok(launch(u32::try_from(site).unwrap(), revision))
        })
    }

    fn record_link<'a>(
        &'a self,
        _: &'a AdmitRequest,
        _: u64,
        _: i64,
    ) -> BoxFuture<'a, Result<(), FrontError>> {
        Box::pin(async { Ok(()) })
    }
}

/// A front on `place`'s socket with `directory`.
struct Front {
    socket: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Front {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_front(
    place: &Place,
    extra: &[(&str, &str)],
    directory: Arc<FakeDirectory>,
) -> Front {
    let env = place.env(extra);
    let settings = FrontSettings::from_env(&env).unwrap();
    let spec = place.hub_spec(env);
    let socket = spec.socket.clone();
    let task = tokio::spawn(async move {
        run_front_with(spec, settings, echo_worker(), Some(directory))
            .await
            .expect("the front runs");
    });
    let deadline = Instant::now() + Duration::from_secs(20);
    while Client::get_values(&socket, &["FCGI_MPXS_CONNS"])
        .await
        .is_err()
    {
        assert!(Instant::now() < deadline, "the front did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Front { socket, task }
}

/// What a request got back.
struct Answer {
    status: u16,
    body: String,
    /// The echo's JSON line, when a worker answered.
    echo: Option<serde_json::Value>,
}

impl Answer {
    fn env(&self, key: &str) -> Option<String> {
        self.pairs("env")
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn param(&self, key: &str) -> Option<String> {
        self.pairs("params")
            .into_iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn pairs(&self, field: &str) -> Vec<(String, String)> {
        serde_json::from_value(self.echo.as_ref().expect("a worker answered")[field].clone())
            .unwrap()
    }

    fn pid(&self) -> u64 {
        self.echo.as_ref().expect("a worker answered")["pid"]
            .as_u64()
            .unwrap()
    }

    fn code(&self) -> String {
        serde_json::from_str::<serde_json::Value>(&self.body).unwrap()["code"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

/// The params of a GET of `uri`, with `extra` after them.
fn get_params(uri: &str, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    [
        ("REQUEST_METHOD", "GET"),
        ("REQUEST_URI", uri),
        ("CONTENT_LENGTH", "0"),
    ]
    .iter()
    .chain(extra)
    .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
    .collect()
}

/// Sends a GET of `uri` (with `extra` params) to `socket` and reads the whole answer.
async fn get(socket: &Path, uri: &str, extra: &[(&str, &str)]) -> Answer {
    send_params(socket, get_params(uri, extra)).await
}

/// [`get`] to the leased worker, tagged as its lease tags (a hub or lane worker asks for the front's tag).
async fn get_leased(lease: &Lease, uri: &str, extra: &[(&str, &str)]) -> Answer {
    let mut params = get_params(uri, extra);
    lease.tag(&mut params);
    send_params(lease.socket(), params).await
}

/// Sends `params` and no body to `socket`, and reads the whole answer.
async fn send_params(socket: &Path, params: Vec<(String, String)>) -> Answer {
    let params: Vec<(Vec<u8>, Vec<u8>)> = params
        .into_iter()
        .map(|(k, v)| (k.into_bytes(), v.into_bytes()))
        .collect();
    let body = futures_util::stream::iter(Vec::<std::io::Result<Bytes>>::new());
    let mut response = Client::request(socket, params, body)
        .await
        .expect("the request is sent");
    let mut stdout = Vec::new();
    while let Some(event) = response.next().await {
        match event.expect("an event") {
            Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
            Event::Stderr(_) => {}
            Event::End(_) => break,
        }
    }
    let text = String::from_utf8(stdout).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("a CGI answer");
    let status = head
        .lines()
        .find_map(|line| line.strip_prefix("Status: "))
        .map_or(200, |s| s[..3].parse().unwrap());
    let echo = (status == 200).then(|| {
        serde_json::from_str(body.lines().next().expect("the echo line")).expect("the echo JSON")
    });
    Answer {
        status,
        body: body.to_string(),
        echo,
    }
}

fn member_uri(site: u64) -> String {
    format!("/wp-json/ss-admin-api/v1/sites/{site}/router")
}

fn alive(pid: u64) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(i32::try_from(pid).unwrap(), 0) == 0 }
}

async fn wait_until_gone(pid: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(Instant::now() < deadline, "worker {pid} still runs");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Sends one echo request on a leased worker's socket and returns the worker's pid.
/// The pid of the leased worker, asked with the hop tag its lease gives (a hub or lane worker asks for one).
async fn echo_leased(lease: &Lease) -> u64 {
    get_leased(lease, "/wp-json/", &[]).await.pid()
}

async fn echo_on(socket: &Path, sleep_ms: u64) -> u64 {
    let sleep = sleep_ms.to_string();
    let answer = get(socket, "/wp-json/", &[("ECHO_SLEEP_MS", &sleep)]).await;
    answer.pid()
}

#[tokio::test]
async fn two_members_get_two_pools_and_never_each_others_requests() {
    let place = Place::new(2);
    let directory = FakeDirectory::with(&[1, 2]);
    let front = start_front(&place, &[], directory.clone()).await;
    // Each member's pool starts at its first request; concurrent first requests may each fetch the launch.
    for site in [1, 2] {
        assert_eq!(get(&front.socket, &member_uri(site), &[]).await.status, 200);
    }
    let mut pids: HashMap<String, BTreeSet<u64>> = HashMap::new();
    let mut tasks = Vec::new();
    for i in 0..20u64 {
        let socket = front.socket.clone();
        let site = 1 + i % 2;
        tasks.push(tokio::spawn(async move {
            (site, get(&socket, &member_uri(site), &[]).await)
        }));
    }
    for task in tasks {
        let (site, answer) = task.await.unwrap();
        assert_eq!(answer.status, 200, "{}", answer.body);
        let id = answer.env("SPEEDYSPEC_INSTALLATION_ID").unwrap();
        assert_eq!(
            id,
            installation(u32::try_from(site).unwrap()).as_str(),
            "site {site} landed on another installation"
        );
        assert_eq!(
            answer.env("SPEEDYSPEC_APP_ROLE").as_deref(),
            Some("admin-api-member")
        );
        pids.entry(id).or_default().insert(answer.pid());
    }
    assert_eq!(pids.len(), 2);
    let mut all = pids.values();
    let (one, two) = (all.next().unwrap(), all.next().unwrap());
    assert!(one.is_disjoint(two), "a worker served both members");
    // Each member was launched once; later requests found its pool running.
    assert_eq!(directory.launches.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_member_sees_the_rewritten_request_and_its_root() {
    let place = Place::new(1);
    let front = start_front(&place, &[], FakeDirectory::with(&[1])).await;
    let answer = get(
        &front.socket,
        "/wp-json/ss-admin-api/v1/sites/1/sites/3/router?x=1",
        &[("QUERY_STRING", "x=1")],
    )
    .await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(
        answer.param("REQUEST_URI").as_deref(),
        Some("/wp-json/ss-admin-api/v1/router?x=1")
    );
    assert_eq!(answer.param("QUERY_STRING").as_deref(), Some("x=1"));
    assert_eq!(
        answer.param("SPEEDYSPEC_MEMBER_ROOT").as_deref(),
        Some("/wp-json/ss-admin-api/v1/sites/1/sites/3/")
    );
    assert_eq!(answer.param("SPEEDYSPEC_MEMBER_BLOG").as_deref(), Some("3"));
}

#[tokio::test]
async fn the_hub_and_preflights_stay_with_the_hub() {
    let place = Place::new(1);
    let directory = FakeDirectory::with(&[1]);
    let front = start_front(&place, &[], directory.clone()).await;
    let hub = get(&front.socket, "/wp-json/ss-admin-api/v1/sites", &[]).await;
    assert_eq!(hub.env("SPEEDYSPEC_INSTALLATION_ID").as_deref(), Some(HUB));
    let preflight = {
        let params = [("REQUEST_METHOD", "OPTIONS")];
        // REQUEST_METHOD is sent twice otherwise: build the request by hand.
        let mut all: Vec<(Vec<u8>, Vec<u8>)> =
            vec![(b"REQUEST_URI".to_vec(), member_uri(1).into_bytes())];
        all.extend(
            params
                .iter()
                .map(|(k, v)| (k.as_bytes().to_vec(), v.as_bytes().to_vec())),
        );
        let body = futures_util::stream::iter(Vec::<std::io::Result<Bytes>>::new());
        let mut response = Client::request(&front.socket, all, body).await.unwrap();
        let mut stdout = Vec::new();
        while let Some(Ok(event)) = response.next().await {
            match event {
                Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
                Event::End(_) => break,
                Event::Stderr(_) => {}
            }
        }
        String::from_utf8(stdout).unwrap()
    };
    assert!(preflight.contains(HUB), "{preflight}");
    assert_eq!(directory.admits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_unknown_site_gets_the_hubs_answer() {
    let place = Place::new(0);
    let front = start_front(&place, &[], FakeDirectory::with(&[])).await;
    let answer = get(&front.socket, &member_uri(7), &[]).await;
    assert_eq!(answer.status, 404, "{}", answer.body);
    assert_eq!(answer.code(), "ss_admin_member_not_found");
}

#[tokio::test]
async fn max_member_pools_zero_turns_members_off_and_leaves_the_hub() {
    let place = Place::new(1);
    let directory = FakeDirectory::with(&[1]);
    let front = start_front(
        &place,
        &[("SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS", "0")],
        directory.clone(),
    )
    .await;
    let member = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(member.status, 503, "{}", member.body);
    assert_eq!(member.code(), "ss_admin_member_unreachable");
    assert_eq!(directory.admits.load(Ordering::SeqCst), 0);
    let hub = get(&front.socket, "/wp-json/", &[]).await;
    assert_eq!(hub.status, 200);

    let supervisor = place
        .supervisor(&[("SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS", "0")])
        .await;
    assert!(matches!(
        supervisor.ensure_member(launch(1, 1)).await,
        Err(FrontError::MembersOff)
    ));
}

#[tokio::test]
async fn a_new_revision_drains_the_old_workers_after_their_request() {
    let place = Place::new(1);
    let supervisor = Arc::new(place.supervisor(&[]).await);
    supervisor.ensure_member(launch(1, 1)).await.unwrap();
    assert!(supervisor.has_member(&installation(1), 1));
    let key = PoolKey::Member(installation(1));
    let lease = supervisor.acquire(&key).await.unwrap();
    let socket = lease.socket().to_path_buf();
    let in_flight = tokio::spawn(async move { echo_on(&socket, 600).await });
    tokio::time::sleep(Duration::from_millis(150)).await;

    supervisor.ensure_member(launch(1, 2)).await.unwrap();
    assert!(supervisor.has_member(&installation(1), 2));
    assert!(!supervisor.has_member(&installation(1), 3));

    // The old worker finishes its request, then stops.
    let old = in_flight.await.unwrap();
    assert!(alive(old));
    supervisor.release(lease, Fate::Answered);
    wait_until_gone(old).await;

    let lease = supervisor.acquire(&key).await.unwrap();
    let new = echo_on(lease.socket(), 0).await;
    assert_ne!(new, old);
    supervisor.release(lease, Fate::Answered);
}

#[tokio::test]
async fn an_idle_member_pool_stops() {
    let place = Place::new(1);
    let supervisor = place
        .supervisor(&[("SPEEDYSPEC_FRONT_IDLE_SECS", "1")])
        .await;
    supervisor.ensure_member(launch(1, 1)).await.unwrap();
    let lease = supervisor
        .acquire(&PoolKey::Member(installation(1)))
        .await
        .unwrap();
    let pid = echo_on(lease.socket(), 0).await;
    supervisor.release(lease, Fate::Answered);
    assert!(supervisor.has_member(&installation(1), 1));
    let deadline = Instant::now() + Duration::from_secs(5);
    while supervisor.has_member(&installation(1), 1) {
        assert!(Instant::now() < deadline, "the idle pool still runs");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    wait_until_gone(pid).await;
    // The hub pool is never stopped for idleness.
    let hub = supervisor.acquire(&PoolKey::Hub).await.unwrap();
    supervisor.release(hub, Fate::Answered);
}

#[tokio::test]
async fn the_33rd_pool_stops_the_least_recently_used_idle_one() {
    let place = Place::new(33);
    let supervisor = place.supervisor(&[]).await;
    for n in 1..=32 {
        supervisor.ensure_member(launch(n, 1)).await.unwrap();
    }
    // Member 1 is used again, so member 2 is now the least recently used.
    let lease = supervisor
        .acquire(&PoolKey::Member(installation(1)))
        .await
        .unwrap();
    supervisor.release(lease, Fate::Answered);
    supervisor.ensure_member(launch(33, 1)).await.unwrap();
    assert!(supervisor.has_member(&installation(33), 1));
    assert!(supervisor.has_member(&installation(1), 1));
    assert!(!supervisor.has_member(&installation(2), 1));
    for n in 3..=32 {
        assert!(supervisor.has_member(&installation(n), 1), "member {n}");
    }
}

#[tokio::test]
async fn no_idle_pool_to_stop_answers_503() {
    let place = Place::new(2);
    let supervisor = place
        .supervisor(&[("SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS", "1")])
        .await;
    supervisor.ensure_member(launch(1, 1)).await.unwrap();
    let busy = supervisor
        .acquire(&PoolKey::Member(installation(1)))
        .await
        .unwrap();
    assert!(matches!(
        supervisor.ensure_member(launch(2, 1)).await,
        Err(FrontError::PoolsFull)
    ));
    supervisor.release(busy, Fate::Answered);
    supervisor.ensure_member(launch(2, 1)).await.unwrap();
    assert!(!supervisor.has_member(&installation(1), 1));

    // Through the front, the client gets a 503.
    let place = Place::new(2);
    let front = start_front(
        &place,
        &[("SPEEDYSPEC_FRONT_MAX_MEMBER_POOLS", "1")],
        FakeDirectory::with(&[1, 2]),
    )
    .await;
    let socket = front.socket.clone();
    let slow =
        tokio::spawn(
            async move { get(&socket, &member_uri(1), &[("ECHO_SLEEP_MS", "800")]).await },
        );
    tokio::time::sleep(Duration::from_millis(300)).await;
    let refused = get(&front.socket, &member_uri(2), &[]).await;
    assert_eq!(refused.status, 503, "{}", refused.body);
    assert_eq!(refused.code(), "ss_admin_member_unreachable");
    assert_eq!(slow.await.unwrap().status, 200);
}

#[tokio::test]
async fn a_member_failing_at_boot_answers_502_and_backs_off_while_the_hub_answers() {
    let place = Place::new(1);
    place.exit_at_boot(1);
    let front = start_front(&place, &[], FakeDirectory::with(&[1])).await;
    let first = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(first.status, 502, "{}", first.body);
    assert_eq!(first.code(), "ss_admin_member_unreachable");
    assert!(!first.body.contains(PASSWORD_PREFIX));
    assert_eq!(place.boots(1), 1);

    // Within the back-off, the member answers 502 at once, without starting a worker, and the hub is not held up.
    for _ in 0..5 {
        let started = Instant::now();
        let again = get(&front.socket, &member_uri(1), &[]).await;
        assert_eq!(again.status, 502);
        assert!(started.elapsed() < Duration::from_millis(200));
        let started = Instant::now();
        let hub = get(&front.socket, "/wp-json/", &[]).await;
        assert_eq!(hub.status, 200);
        assert!(
            started.elapsed() < Duration::from_millis(50),
            "the hub took {:?}",
            started.elapsed()
        );
    }
    assert_eq!(place.boots(1), 1, "the back-off started no worker");

    // After the first second, one more start is tried; the next waits two seconds.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(get(&front.socket, &member_uri(1), &[]).await.status, 502);
    assert_eq!(place.boots(1), 2);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert_eq!(get(&front.socket, &member_uri(1), &[]).await.status, 502);
    assert_eq!(place.boots(1), 2, "the second back-off is two seconds");
}

#[tokio::test]
async fn a_member_past_the_request_timeout_answers_504_and_frees_its_lease() {
    let place = Place::new(1);
    let front = start_front(
        &place,
        &[
            ("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "1"),
            ("SPEEDYSPEC_FRONT_MEMBER_MAX", "1"),
        ],
        FakeDirectory::with(&[1]),
    )
    .await;
    // The first request starts the member's pool within the 1 s timeout; on a loaded machine it may need another try.
    let mut first = get(&front.socket, &member_uri(1), &[]).await;
    for _ in 0..3 {
        if first.status == 200 {
            break;
        }
        first = get(&front.socket, &member_uri(1), &[]).await;
    }
    assert_eq!(first.status, 200, "{}", first.body);
    let slow = get(&front.socket, &member_uri(1), &[("ECHO_SLEEP_MS", "3000")]).await;
    assert_eq!(slow.status, 504, "{}", slow.body);
    assert_eq!(slow.code(), "ss_admin_member_unreachable");
    assert!(!slow.body.contains(PASSWORD_PREFIX));
    // The pool's one slot is free again, and after a quiet spell the timed-out worker is replaced at once.
    let next = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(next.status, 200, "{}", next.body);
    assert_ne!(next.pid(), first.pid(), "the timed-out worker was stopped");
}

#[tokio::test]
async fn a_members_password_reaches_its_worker_by_environment_only() {
    let place = Place::new(1);
    let front = start_front(&place, &[], FakeDirectory::with(&[1])).await;
    let answer = get(&front.socket, &member_uri(1), &[]).await;
    let password = format!("{PASSWORD_PREFIX}1");
    assert_eq!(answer.env("DB_PASSWORD"), Some(password.clone()));
    let argv: Vec<String> =
        serde_json::from_value(answer.echo.as_ref().unwrap()["argv"].clone()).unwrap();
    assert_eq!(
        argv[1..],
        ["worker".to_string(), "--spec-stdin".to_string()]
    );
    assert!(argv.iter().all(|arg| !arg.contains(&password)));
    assert!(
        answer
            .pairs("params")
            .iter()
            .all(|(k, v)| !k.contains(&password) && !v.contains(&password))
    );
}

#[tokio::test]
async fn broken_hub_workers_beyond_the_burst_wait_for_a_token() {
    let place = Place::new(0);
    let supervisor = place
        .supervisor(&[
            ("SPEEDYSPEC_FRONT_HUB_MIN", "1"),
            ("SPEEDYSPEC_FRONT_HUB_MAX", "1"),
        ])
        .await;
    // A client that goes away mid-request breaks its worker, which is stopped. The bucket (one token, as max is 1)
    // replaces it at once.
    let lease = supervisor.acquire(&PoolKey::Hub).await.unwrap();
    supervisor.release(lease, Fate::Broken);
    let started = Instant::now();
    let lease = supervisor.acquire(&PoolKey::Hub).await.unwrap();
    assert!(started.elapsed() < Duration::from_millis(240));
    // Broken again at once: the next replacement waits for the next token, 250 ms after the first.
    supervisor.release(lease, Fate::Broken);
    let lease = supervisor.acquire(&PoolKey::Hub).await.unwrap();
    let waited = started.elapsed();
    // Bounds widened for a loaded machine: the token is due at 250 ms, and the wait is capped at 1 s.
    assert!(
        waited >= Duration::from_millis(150) && waited < Duration::from_millis(1500),
        "replaced after {waited:?}"
    );
    supervisor.release(lease, Fate::Answered);
}

#[tokio::test]
async fn an_abort_flood_on_the_hub_still_lets_an_honest_request_through_in_time() {
    let place = Place::new(0);
    let supervisor = Arc::new(
        place
            .supervisor(&[
                ("SPEEDYSPEC_FRONT_HUB_MIN", "1"),
                ("SPEEDYSPEC_FRONT_HUB_MAX", "2"),
            ])
            .await,
    );
    let stop = Arc::new(AtomicBool::new(false));
    let flood = {
        let (supervisor, stop) = (supervisor.clone(), stop.clone());
        tokio::spawn(async move {
            let mut broken = 0u32;
            while !stop.load(Ordering::SeqCst) {
                let lease = supervisor.acquire(&PoolKey::Hub).await.unwrap();
                supervisor.release(lease, Fate::Broken);
                broken += 1;
                tokio::task::yield_now().await;
            }
            broken
        })
    };
    // The request timeout a hub request would have: honest requests interleaved with the flood each get a worker,
    // and an answer, well within it.
    let request_timeout = Duration::from_secs(3);
    let flooding = Instant::now();
    let mut honest = 0;
    while flooding.elapsed() < Duration::from_secs(3) {
        honest += 1;
        let started = Instant::now();
        let lease = tokio::time::timeout(request_timeout, supervisor.acquire(&PoolKey::Hub))
            .await
            .expect("an honest request gets a worker within the request timeout")
            .unwrap();
        let pid = echo_leased(&lease).await;
        assert!(pid > 0);
        assert!(started.elapsed() < request_timeout);
        supervisor.release(lease, Fate::Answered);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    stop.store(true, Ordering::SeqCst);
    let broken = flood.await.unwrap();
    // The flood is bounded by the bucket (a burst of 2, then one every 250 ms): about 14 in 3 s, fewer on a loaded
    // machine, where worker starts are slow.
    assert!(broken >= 3, "the flood broke only {broken} workers");
    assert!(honest >= 3, "only {honest} honest requests");
}

#[tokio::test]
async fn a_stale_launch_never_rolls_a_member_back() {
    let place = Place::new(1);
    let supervisor = place.supervisor(&[]).await;
    supervisor.ensure_member(launch(1, 2)).await.unwrap();
    let key = PoolKey::Member(installation(1));
    let lease = supervisor.acquire(&key).await.unwrap();
    let pid = echo_on(lease.socket(), 0).await;
    supervisor.release(lease, Fate::Answered);

    // The older launch arrives late: a no-op, and the request uses the running pool.
    supervisor.ensure_member(launch(1, 1)).await.unwrap();
    assert!(supervisor.has_member(&installation(1), 2));
    let lease = supervisor.acquire(&key).await.unwrap();
    assert_eq!(
        echo_on(lease.socket(), 0).await,
        pid,
        "the newer pool still serves"
    );
    supervisor.release(lease, Fate::Answered);
    assert!(alive(pid));
}

#[tokio::test]
async fn a_launch_older_than_the_admitted_revision_answers_502_without_a_relaunch_loop() {
    let place = Place::new(1);
    let directory = FakeDirectory::with(&[]);
    directory.revisions.lock().unwrap().insert(1, 2);
    directory.stale_launches.store(true, Ordering::SeqCst);
    let front = start_front(&place, &[], directory.clone()).await;
    for _ in 0..3 {
        let answer = get(&front.socket, &member_uri(1), &[]).await;
        assert_eq!(answer.status, 502, "{}", answer.body);
        assert_eq!(answer.code(), "ss_admin_member_unreachable");
    }
    assert_eq!(
        directory.launches.load(Ordering::SeqCst),
        1,
        "the stale launch is not fetched again on every request"
    );
    assert_eq!(place.boots(1), 0, "no pool started from the stale launch");
    // Once the hub's launch catches up (after the pause), the member is served.
    directory.stale_launches.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let answer = get(&front.socket, &member_uri(1), &[]).await;
    assert_eq!(answer.status, 200, "{}", answer.body);
    assert_eq!(directory.launches.load(Ordering::SeqCst), 2);
}

/// Set in the child process `secrets_never_reach_the_fronts_stderr` runs.
const STDERR_CHILD: &str = "SS_FRONT_TEST_STDERR_CHILD";

/// Run by `secrets_never_reach_the_fronts_stderr` in a child process, whose stderr it reads: a front logs a
/// directory error (whose message carries a password) and a member_spec refusal (a launch whose site directory is
/// missing). Does nothing in a normal run.
#[tokio::test]
async fn stderr_child() {
    if std::env::var_os(STDERR_CHILD).is_none() {
        return;
    }
    let place = Place::new(1);
    let directory = FakeDirectory::with(&[1, 2]);
    directory.failing_launches.store(true, Ordering::SeqCst);
    let front = start_front(&place, &[], directory.clone()).await;
    assert_eq!(get(&front.socket, &member_uri(1), &[]).await.status, 502);
    directory.failing_launches.store(false, Ordering::SeqCst);
    // Member 2 has no site directory: member_spec refuses its launch.
    assert_eq!(get(&front.socket, &member_uri(2), &[]).await.status, 502);
}

#[test]
fn secrets_never_reach_the_fronts_stderr() {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["stderr_child", "--exact", "--nocapture", "--test-threads=1"])
        .env(STDERR_CHILD, "1")
        .output()
        .expect("the child test runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("php_front_member_failed"), "{stderr}");
    assert!(stderr.contains("php_front_member_spec_refused"), "{stderr}");
    assert!(!stderr.contains(PASSWORD_PREFIX), "{stderr}");
    assert!(!stderr.contains("the hub said no"), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains(PASSWORD_PREFIX), "{stdout}");
}

/// A member request whose body the test sends chunk by chunk, and drops (aborting) when it likes.
struct Upload {
    chunks: Option<tokio::sync::mpsc::Sender<std::io::Result<Bytes>>>,
    response: speedyspec_fastcgi::Response,
}

impl Upload {
    /// Starts a POST of `uri` that declares `content_length` and sends no body yet.
    async fn start(socket: &Path, uri: &str, content_length: usize) -> Upload {
        let params: Vec<(Vec<u8>, Vec<u8>)> = vec![
            (b"REQUEST_METHOD".to_vec(), b"POST".to_vec()),
            (b"REQUEST_URI".to_vec(), uri.as_bytes().to_vec()),
            (
                b"CONTENT_LENGTH".to_vec(),
                content_length.to_string().into_bytes(),
            ),
        ];
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        let body = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|chunk| (chunk, rx))
        });
        let response = Client::request(socket, params, body)
            .await
            .expect("the request is sent");
        Upload {
            chunks: Some(tx),
            response,
        }
    }

    async fn send(&self, bytes: usize) {
        self.chunks
            .as_ref()
            .expect("the body is open")
            .send(Ok(Bytes::from(vec![b'x'; bytes])))
            .await
            .expect("the body is read");
    }

    /// Ends the body and reads the whole answer: its status, its head and its body.
    async fn finish(mut self) -> (u16, String, String) {
        drop(self.chunks.take());
        let mut stdout = Vec::new();
        while let Some(event) = self.response.next().await {
            match event.expect("an event") {
                Event::Stdout(bytes) => stdout.extend_from_slice(&bytes),
                Event::Stderr(_) => {}
                Event::End(_) => break,
            }
        }
        let text = String::from_utf8(stdout).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").expect("a CGI answer");
        let status = head
            .lines()
            .find_map(|line| line.strip_prefix("Status: "))
            .map_or(200, |s| s[..3].parse().unwrap());
        (status, head.to_string(), body.to_string())
    }

    /// The client goes away part way through its body: the body ends in an error and the connection closes.
    async fn abort(mut self) {
        if let Some(chunks) = self.chunks.take() {
            let _ = chunks
                .send(Err(std::io::Error::other("the client went away")))
                .await;
        }
        drop(self.response);
    }
}

/// A member POST of `bytes` bytes, sent whole.
async fn upload(socket: &Path, site: u64, bytes: usize) -> (u16, String, String) {
    let upload = Upload::start(socket, &member_uri(site), bytes).await;
    if bytes > 0 {
        upload.send(bytes).await;
    }
    upload.finish().await
}

/// A cap of 1000 bytes a request and a budget of 1500 held across the front.
const SMALL_BUDGET: [(&str, &str); 2] = [
    ("SPEEDYSPEC_FRONT_MAX_BUFFERED_BODY", "1000"),
    ("SPEEDYSPEC_FRONT_BUFFERED_BUDGET", "1500"),
];

#[tokio::test]
async fn a_body_past_the_fronts_budget_answers_503_and_the_budget_frees_after() {
    let place = Place::new(2);
    let front = start_front(&place, &SMALL_BUDGET, FakeDirectory::with(&[1, 2])).await;
    // The first upload holds 1000 bytes of the budget while its body arrives.
    let first = Upload::start(&front.socket, &member_uri(1), 1000).await;
    first.send(400).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    // A second would take the front past 1500: refused at once, its body unread, with a retry hint.
    let (status, head, body) = upload(&front.socket, 2, 1000).await;
    assert_eq!(status, 503, "{body}");
    let error: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["code"], "ss_admin_unavailable");
    assert!(head.lines().any(|line| line == "Retry-After: 1"), "{head}");
    // A request with no body is not held, and goes on.
    assert_eq!(get(&front.socket, &member_uri(2), &[]).await.status, 200);
    // The first finishes whole.
    first.send(600).await;
    let (status, _, body) = first.finish().await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body.lines().nth(1).map(str::len), Some(1000));
    // Its bytes are free again: the second fits now.
    let (status, _, body) = upload(&front.socket, 2, 1000).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn an_aborted_upload_releases_its_bytes() {
    let place = Place::new(2);
    let front = start_front(&place, &SMALL_BUDGET, FakeDirectory::with(&[1, 2])).await;
    let first = Upload::start(&front.socket, &member_uri(1), 1000).await;
    first.send(400).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(upload(&front.socket, 2, 1000).await.0, 503);
    first.abort().await;
    // The front sees the client go and lets its bytes go with it.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (status, _, body) = upload(&front.socket, 2, 1000).await;
        if status == 200 {
            break;
        }
        assert_eq!(status, 503, "{body}");
        assert!(
            Instant::now() < deadline,
            "the aborted upload still holds its bytes"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_body_past_the_per_request_cap_answers_413() {
    let place = Place::new(1);
    let front = start_front(&place, &SMALL_BUDGET, FakeDirectory::with(&[1])).await;
    // Declared too large: refused before its body is read.
    let (status, _, body) = upload(&front.socket, 1, 1001).await;
    assert_eq!(status, 413, "{body}");
    let error: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(error["code"], "ss_admin_request_too_large");
    // Declared small, sent large: refused as it passes the cap.
    let short = Upload::start(&front.socket, &member_uri(1), 10).await;
    short.send(1001).await;
    let (status, _, body) = short.finish().await;
    assert_eq!(status, 413, "{body}");
    // The budget holds nothing afterwards: a full-size body goes on.
    assert_eq!(upload(&front.socket, 1, 1000).await.0, 200);
}

#[tokio::test]
async fn an_upload_past_the_request_timeout_releases_its_bytes() {
    let place = Place::new(2);
    let mut env = SMALL_BUDGET.to_vec();
    env.push(("SPEEDYSPEC_FRONT_TIMEOUT_SECS", "1"));
    let front = start_front(&place, &env, FakeDirectory::with(&[1, 2])).await;
    // The client stays connected but sends no more: the front's request timeout ends it.
    let stalled = Upload::start(&front.socket, &member_uri(1), 1000).await;
    stalled.send(400).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(upload(&front.socket, 2, 1000).await.0, 503);
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let (status, _, body) = upload(&front.socket, 2, 1000).await;
    assert_eq!(status, 200, "{body}");
    drop(stalled);
}

/// A hub worker serves the front's tagged requests alone: a process that opens its socket (a member's PHP runs as the
/// same OS user) and sends no tag, a tag for another worker, or one already served is refused 403. A member's worker
/// asks for no tag.
#[tokio::test]
async fn a_hub_worker_serves_only_requests_the_front_tagged_for_it() {
    let place = Place::new(1);
    let supervisor = place
        .supervisor(&[
            ("SPEEDYSPEC_FRONT_HUB_MIN", "2"),
            ("SPEEDYSPEC_FRONT_HUB_MAX", "2"),
        ])
        .await;
    let one = supervisor.acquire(&PoolKey::Hub).await.unwrap();
    let two = supervisor.acquire(&PoolKey::Hub).await.unwrap();
    let untagged = get(one.socket(), "/wp-json/", &[("REMOTE_ADDR", "")]).await;
    assert_eq!(untagged.status, 403, "{}", untagged.body);
    assert_eq!(untagged.code(), "ss_front_hop_refused");

    let mut tagged = get_params("/wp-json/", &[("REMOTE_ADDR", "")]);
    one.tag(&mut tagged);
    // Another worker refuses the first one's tag.
    assert_eq!(send_params(two.socket(), tagged.clone()).await.status, 403);
    let served = send_params(one.socket(), tagged.clone()).await;
    assert_eq!(served.status, 200, "{}", served.body);
    assert!(
        served.param("SPEEDYSPEC_FRONT_HOP").is_none(),
        "the worker removes the tag before anything reads the params"
    );
    // Served once: the same tag again is refused.
    assert_eq!(send_params(one.socket(), tagged).await.status, 403);
    supervisor.release(one, Fate::Answered);
    supervisor.release(two, Fate::Answered);

    supervisor.ensure_member(launch(1, 1)).await.unwrap();
    let member = supervisor
        .acquire(&PoolKey::Member(installation(1)))
        .await
        .unwrap();
    assert_eq!(get(member.socket(), "/wp-json/", &[]).await.status, 200);
    supervisor.release(member, Fate::Answered);
}

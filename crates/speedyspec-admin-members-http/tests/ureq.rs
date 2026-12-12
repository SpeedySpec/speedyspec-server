//! The ureq transport against a local std `TcpListener` stub, through the token gateway: what the remote receives,
//! the timeout, the response cap, redirects, and that the token never comes back.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_members::{ForwardedCall, RemoteAdminApi, TokenGateway};
use speedyspec_admin_members_contracts::*;
use speedyspec_admin_members_http::UreqRemoteAdminApi;
use speedyspec_operation_contracts::Value;
use speedyspec_secrets_contracts::{Secret, Zeroizing};

const TOKEN: &str = "sst_abcdefghijklmnopqrstuvwxyz0123456789";
const INSTALLATION: &str = "22222222-2222-4222-8222-222222222222";
const MEMBER_ROOT: &str = "/wp-json/ss-admin-api/v1/sites/12/";
const MIB: usize = 1024 * 1024;

/// One request as the stub read it.
#[derive(Debug, Clone)]
struct Received {
    line: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Received {
    fn all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }
}

type Respond = dyn Fn(&mut TcpStream) + Send + Sync;

/// A local HTTP/1.1 server that records each request and answers with `respond`.
struct Stub {
    port: u16,
    received: Arc<Mutex<Vec<Received>>>,
    hits: Arc<AtomicUsize>,
}

impl Stub {
    fn start(respond: impl Fn(&mut TcpStream) + Send + Sync + 'static) -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::new()));
        let hits = Arc::new(AtomicUsize::new(0));
        let respond: Arc<Respond> = Arc::new(respond);
        let (r, h) = (received.clone(), hits.clone());
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                h.fetch_add(1, Ordering::SeqCst);
                let (r, respond) = (r.clone(), respond.clone());
                thread::spawn(move || {
                    if let Some(request) = read_request(&mut stream) {
                        r.lock().unwrap().push(request);
                    }
                    respond(&mut stream);
                });
            }
        });
        Stub {
            port,
            received,
            hits,
        }
    }

    fn connection(&self) -> TokenConnection {
        TokenConnection {
            admin_api: format!("http://127.0.0.1:{}", self.port),
            rest_root: "/wp-json/".into(),
        }
    }

    fn received(&self) -> Vec<Received> {
        self.received.lock().unwrap().clone()
    }
}

fn read_request(stream: &mut TcpStream) -> Option<Received> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut headers = Vec::new();
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).ok()?;
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        let (k, v) = header.split_once(':')?;
        headers.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    let length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Received {
        line: line.trim_end().to_owned(),
        headers,
        body,
    })
}

fn answer(stream: &mut TcpStream, status: &str, headers: &[(&str, &str)], body: &[u8]) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn json(stream: &mut TcpStream, body: &str) {
    answer(
        stream,
        "200 OK",
        &[("Content-Type", "application/json")],
        body.as_bytes(),
    );
}

/// A JSON string of `size` bytes in all.
fn big_json(size: usize) -> Vec<u8> {
    let mut body = Vec::with_capacity(size);
    body.push(b'"');
    body.resize(size - 1, b'a');
    body.push(b'"');
    body
}

struct Secrets;
impl ConnectionSecrets for Secrets {
    fn put(&self, _: &SecretRef, _: &[u8], _: u64) -> Result<(), MembersError> {
        Ok(())
    }
    fn reveal(&self, s: &SecretRef) -> Result<Option<Secret>, MembersError> {
        let installation = InstallationId::parse(INSTALLATION).unwrap();
        assert_eq!(s, &SecretRef::token(&installation));
        Ok(Some(Secret::new(
            Zeroizing::new(TOKEN.as_bytes().to_vec()),
            "0123456789abcdef".into(),
        )))
    }
    fn delete(&self, _: &SecretRef, _: u64) -> Result<bool, MembersError> {
        Ok(true)
    }
}

fn member(conn: TokenConnection) -> Member {
    Member {
        id: MemberId::new(12).unwrap(),
        installation: InstallationId::parse(INSTALLATION).unwrap(),
        name: "m".into(),
        home: "https://m.example".into(),
        site_url: "https://m.example".into(),
        network: None,
        connection: Connection::Token(conn),
        revision: 1,
    }
}

fn get(path: &str) -> ForwardedCall {
    ForwardedCall {
        method: "GET".into(),
        path: path.into(),
        query: String::new(),
        body: Vec::new(),
        headers: Vec::new(),
    }
}

fn forward(stub: &Stub, call: ForwardedCall, admin_base: Option<&str>) -> AdminReply {
    let gateway = TokenGateway::new(
        Rc::new(UreqRemoteAdminApi::loopback_http_for_tests()),
        Rc::new(Secrets),
    );
    gateway.forward(&member(stub.connection()), call, admin_base, MEMBER_ROOT)
}

fn assert_unreachable(reply: &AdminReply) {
    assert_eq!(reply.status, 502, "{:?}", reply.status);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::from("ss_admin_member_unreachable"))
    );
    assert!(!format!("{reply:?}").contains(TOKEN));
}

#[test]
fn the_remote_receives_the_request_line_the_bearer_and_only_the_allowed_headers() {
    let stub = Stub::start(|s| json(s, "{}"));
    let call = ForwardedCall {
        method: "PUT".into(),
        path: "settings/general".into(),
        query: "context=edit".into(),
        body: br#"{"title":"T"}"#.to_vec(),
        headers: [
            ("Content-Type", "application/json"),
            ("Accept", "application/json"),
            ("Accept-Language", "fr"),
            ("If-Match", "\"r1\""),
            ("If-None-Match", "\"r0\""),
            ("Cookie", "wordpress_logged_in=abc"),
            ("Authorization", "Bearer sst_the_users_own"),
            ("X-WP-Nonce", "n"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    };
    let reply = forward(&stub, call, Some("https://admin.example/"));
    assert_eq!(reply.status, 200);
    let received = stub.received();
    assert_eq!(received.len(), 1);
    let r = &received[0];
    assert_eq!(
        r.line,
        "PUT /wp-json/ss-admin-api/v1/settings/general?context=edit HTTP/1.1"
    );
    assert_eq!(r.all("Authorization"), [format!("Bearer {TOKEN}").as_str()]);
    assert_eq!(r.all("Content-Type"), ["application/json"]);
    assert_eq!(r.all("Accept"), ["application/json"]);
    assert_eq!(r.all("Accept-Language"), ["fr"]);
    assert_eq!(r.all("If-Match"), ["\"r1\""]);
    assert_eq!(r.all("If-None-Match"), ["\"r0\""]);
    assert_eq!(
        r.all("X-SS-Admin-Base"),
        ["https://admin.example/sites/12/"]
    );
    assert!(r.all("Cookie").is_empty());
    assert!(r.all("X-WP-Nonce").is_empty());
    assert_eq!(r.body, br#"{"title":"T"}"#);
}

#[test]
fn a_remote_that_sleeps_20_s_is_502_within_16_s() {
    let stub = Stub::start(|s| {
        thread::sleep(Duration::from_secs(20));
        json(s, "{}");
    });
    let started = Instant::now();
    let reply = forward(&stub, get("router"), None);
    let took = started.elapsed();
    assert_unreachable(&reply);
    assert!(took <= Duration::from_secs(16), "took {took:?}");
}

#[test]
fn a_30_mib_answer_passes() {
    let body = big_json(30 * MIB);
    let stub =
        Stub::start(move |s| answer(s, "200 OK", &[("Content-Type", "application/json")], &body));
    let reply = forward(&stub, get("router"), None);
    assert_eq!(reply.status, 200);
    let Value::String(s) = &reply.body else {
        panic!("a string")
    };
    assert_eq!(s.len(), 30 * MIB - 2);
}

#[test]
fn a_33_mib_answer_is_502() {
    let body = big_json(33 * MIB);
    let stub =
        Stub::start(move |s| answer(s, "200 OK", &[("Content-Type", "application/json")], &body));
    assert_unreachable(&forward(&stub, get("router"), None));
}

#[test]
fn a_redirect_is_not_followed() {
    let elsewhere = Stub::start(|s| json(s, "{}"));
    let location = format!("http://127.0.0.1:{}/stolen", elsewhere.port);
    let stub =
        Stub::start(move |s| answer(s, "302 Found", &[("Location", location.as_str())], b""));
    let reply = forward(&stub, get("router"), None);
    assert_unreachable(&reply);
    assert!(!format!("{reply:?}").contains("stolen"));
    thread::sleep(Duration::from_millis(200));
    assert_eq!(elsewhere.hits.load(Ordering::SeqCst), 0);
}

#[test]
fn a_sites_answer_has_its_admin_roots_rewritten() {
    let stub = Stub::start(|s| {
        json(
            s,
            r#"[{"id":1,"adminRoot":"https://m.example/wp-json/ss-admin-api/v1/"},{"id":4,"adminRoot":"x"}]"#,
        )
    });
    let reply = forward(&stub, get("sites"), None);
    let Value::List(entries) = &reply.body else {
        panic!("a list")
    };
    assert_eq!(
        entries[0].get("adminRoot"),
        Some(&Value::from("/wp-json/ss-admin-api/v1/sites/12/sites/1/"))
    );
    assert_eq!(
        entries[1].get("adminRoot"),
        Some(&Value::from("/wp-json/ss-admin-api/v1/sites/12/sites/4/"))
    );
}

#[test]
fn the_production_transport_refuses_plain_http_and_never_connects() {
    let stub = Stub::start(|s| json(s, "{}"));
    let token = Secret::new(Zeroizing::new(TOKEN.as_bytes().to_vec()), "0".repeat(16));
    let error = UreqRemoteAdminApi::new()
        .call(&stub.connection(), &token, &get("router"))
        .unwrap_err();
    assert!(!format!("{error:?} {error}").contains(TOKEN));
    thread::sleep(Duration::from_millis(200));
    assert_eq!(stub.hits.load(Ordering::SeqCst), 0);
}

#[test]
fn the_test_transport_still_refuses_http_off_loopback_and_credentials_in_the_url() {
    let stub = Stub::start(|s| json(s, "{}"));
    let token = Secret::new(Zeroizing::new(TOKEN.as_bytes().to_vec()), "0".repeat(16));
    let remote = UreqRemoteAdminApi::loopback_http_for_tests();
    for admin_api in [
        "http://example.invalid".to_string(),
        format!("http://user:pw@127.0.0.1:{}", stub.port),
        format!("ftp://127.0.0.1:{}", stub.port),
    ] {
        let conn = TokenConnection {
            admin_api: admin_api.clone(),
            rest_root: "/wp-json/".into(),
        };
        let error = remote.call(&conn, &token, &get("router")).unwrap_err();
        let shown = format!("{error:?} {error}");
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(!shown.contains("pw"), "{shown}");
    }
    thread::sleep(Duration::from_millis(200));
    assert_eq!(stub.hits.load(Ordering::SeqCst), 0);
}

#[test]
fn a_refused_connection_is_502_and_the_error_never_shows_the_token() {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let conn = TokenConnection {
        admin_api: format!("http://127.0.0.1:{port}"),
        rest_root: "/wp-json/".into(),
    };
    let token = Secret::new(Zeroizing::new(TOKEN.as_bytes().to_vec()), "0".repeat(16));
    let error = UreqRemoteAdminApi::loopback_http_for_tests()
        .call(&conn, &token, &get("router"))
        .unwrap_err();
    assert!(!format!("{error:?} {error}").contains(TOKEN));
    let gateway = TokenGateway::new(
        Rc::new(UreqRemoteAdminApi::loopback_http_for_tests()),
        Rc::new(Secrets),
    );
    let reply = gateway.forward(&member(conn), get("router"), None, MEMBER_ROOT);
    assert_unreachable(&reply);
    assert_eq!(reply.body.get("data").and_then(|d| d.get("reason")), None);
}

#[test]
fn a_remote_401_never_carries_its_text_back() {
    let stub = Stub::start(|s| {
        answer(
            s,
            "401 Unauthorized",
            &[
                ("Content-Type", "application/json"),
                ("WWW-Authenticate", "Bearer"),
            ],
            br#"{"code":"ss_admin_invalid_token","message":"remote says no"}"#,
        )
    });
    let reply = forward(&stub, get("router"), None);
    assert_unreachable(&reply);
    assert_eq!(
        reply.body.get("data").and_then(|d| d.get("reason")),
        Some(&Value::from("token"))
    );
    assert!(!format!("{reply:?}").contains("remote says no"));
}

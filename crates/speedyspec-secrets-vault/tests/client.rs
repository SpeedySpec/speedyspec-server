//! `VaultClient`: lazy login, one re-login on 403 for logged-in tokens, and every failure to reach or
//! authenticate to Vault as `Unavailable`, with no token or secret id in any error.

use std::io::Write;
use std::net::TcpListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use speedyspec_secrets_contracts::{SecretsError, Zeroizing};
use speedyspec_secrets_vault::client::{Method, VaultClient, VaultRequest};
use speedyspec_secrets_vault::config::{VaultAuth, VaultConfig};
use speedyspec_secrets_vault::testing::FakeTransport;
use speedyspec_secrets_vault::transport::UreqTransport;

const TOKEN: &str = "s3cr3t-token";
const SECRET_ID: &str = "s3cr3t-id";

fn config(auth: VaultAuth, namespace: Option<&str>) -> VaultConfig {
    let mut vars = vec![
        (
            "SPEEDYSPEC_SECRETS_VAULT_ADDR".to_owned(),
            "https://vault:8200".to_owned(),
        ),
        (
            "SPEEDYSPEC_SECRETS_VAULT_TOKEN".to_owned(),
            "unused".to_owned(),
        ),
    ];
    if let Some(ns) = namespace {
        vars.push((
            "SPEEDYSPEC_SECRETS_VAULT_NAMESPACE".to_owned(),
            ns.to_owned(),
        ));
    }
    let mut c =
        VaultConfig::from_env(&|name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
            .unwrap();
    c.auth = auth;
    c
}

fn token_auth() -> VaultAuth {
    VaultAuth::Token(Zeroizing::new(TOKEN.to_owned()))
}

fn approle() -> VaultAuth {
    VaultAuth::AppRole {
        mount: "approle".to_owned(),
        role_id: "role".to_owned(),
        secret_id: Zeroizing::new(SECRET_ID.to_owned()),
    }
}

fn get(path: &str) -> VaultRequest {
    VaultRequest::new(Method::Get, path, None)
}

fn login_ok(token: &str) -> String {
    format!(r#"{{"auth":{{"client_token":"{token}","lease_duration":3600}}}}"#)
}

fn assert_no_secrets(e: &SecretsError) {
    for text in [format!("{e}"), format!("{e:?}")] {
        assert!(!text.contains(TOKEN), "{text}");
        assert!(!text.contains(SECRET_ID), "{text}");
        assert!(!text.contains("issued-token"), "{text}");
    }
}

#[test]
fn token_auth_sends_token_and_namespace() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(200, "{}");
    let client = VaultClient::new(&config(token_auth(), Some("team-a")), fake.clone());
    assert!(client.call(get("secret/data/x")).unwrap().is_some());
    let sent = fake.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].path, "secret/data/x");
    assert_eq!(sent[0].token.as_deref(), Some(TOKEN));
    assert_eq!(sent[0].namespace.as_deref(), Some("team-a"));
}

#[test]
fn approle_logs_in_lazily() {
    let fake = Rc::new(FakeTransport::new());
    let client = VaultClient::new(&config(approle(), None), fake.clone());
    assert!(fake.requests().is_empty(), "construction sends nothing");

    fake.answer(200, &login_ok("issued-token"));
    fake.answer(200, "{}");
    fake.answer(200, "{}");
    client.call(get("one")).unwrap();
    client.call(get("two")).unwrap();

    let sent = fake.requests();
    assert_eq!(sent.len(), 3);
    assert_eq!(sent[0].method, Method::Post);
    assert_eq!(sent[0].path, "auth/approle/login");
    assert_eq!(sent[0].token, None);
    let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["role_id"], "role");
    assert_eq!(body["secret_id"], SECRET_ID);
    assert_eq!(sent[1].token.as_deref(), Some("issued-token"));
    assert_eq!(sent[2].token.as_deref(), Some("issued-token"));
}

#[test]
fn kubernetes_reads_token_file() {
    let dir = tempfile::tempdir().unwrap();
    let jwt = dir.path().join("token");
    std::fs::File::create(&jwt)
        .unwrap()
        .write_all(b"jwt-from-file\n")
        .unwrap();
    let auth = VaultAuth::Kubernetes {
        mount: "k8s".to_owned(),
        role: "web".to_owned(),
        token_path: jwt,
    };
    let fake = Rc::new(FakeTransport::new());
    fake.answer(200, &login_ok("issued-token"));
    fake.answer(200, "{}");
    VaultClient::new(&config(auth, None), fake.clone())
        .call(get("x"))
        .unwrap();
    let sent = fake.requests();
    assert_eq!(sent[0].path, "auth/k8s/login");
    let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["role"], "web");
    assert_eq!(body["jwt"], "jwt-from-file");

    let missing = VaultAuth::Kubernetes {
        mount: "k8s".to_owned(),
        role: "web".to_owned(),
        token_path: PathBuf::from("/nonexistent/speedyspec/token"),
    };
    let fake = Rc::new(FakeTransport::new());
    match VaultClient::new(&config(missing, None), fake.clone()).call(get("x")) {
        Err(SecretsError::Unavailable(m)) => {
            assert!(m.contains("/nonexistent/speedyspec/token"), "{m}");
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn relogs_once_on_403() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(200, &login_ok("first"));
    fake.answer(403, r#"{"errors":["permission denied"]}"#);
    fake.answer(200, &login_ok("second"));
    fake.answer(200, "{}");
    let client = VaultClient::new(&config(approle(), None), fake.clone());
    assert!(client.call(get("x")).unwrap().is_some());
    let sent = fake.requests();
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[3].token.as_deref(), Some("second"));

    let fake = Rc::new(FakeTransport::new());
    fake.answer(200, &login_ok("first"));
    fake.answer(403, "{}");
    fake.answer(200, &login_ok("second"));
    fake.answer(403, "{}");
    let client = VaultClient::new(&config(approle(), None), fake.clone());
    let err = client.call(get("x")).unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
    let sent = fake.requests();
    assert_eq!(
        sent.iter()
            .filter(|r| r.path == "auth/approle/login")
            .count(),
        2
    );
    assert_eq!(sent.iter().filter(|r| r.path == "x").count(), 2);
}

#[test]
fn static_token_never_relogs() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(403, "{}");
    let client = VaultClient::new(&config(token_auth(), None), fake.clone());
    let err = client.call(get("x")).unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
    assert_eq!(fake.requests().len(), 1);
}

#[test]
fn failed_login_is_unavailable() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(400, r#"{"errors":["invalid role or secret ID"]}"#);
    let client = VaultClient::new(&config(approle(), None), fake.clone());
    let err = client.call(get("x")).unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
}

#[test]
fn five_hundred_is_unavailable() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(503, r#"{"errors":["Vault is sealed"]}"#);
    let err = VaultClient::new(&config(token_auth(), None), fake)
        .call(get("x"))
        .unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
}

#[test]
fn not_found_is_none() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(404, r#"{"errors":[]}"#);
    let answer = VaultClient::new(&config(token_auth(), None), fake)
        .call(get("x"))
        .unwrap();
    assert!(answer.is_none());
}

#[test]
fn other_client_errors_reach_the_caller() {
    let fake = Rc::new(FakeTransport::new());
    fake.answer(
        400,
        r#"{"errors":["check-and-set parameter did not match the current version"]}"#,
    );
    let answer = VaultClient::new(&config(token_auth(), None), fake)
        .call(get("x"))
        .unwrap()
        .unwrap();
    assert_eq!(answer.status, 400);
    assert!(String::from_utf8_lossy(&answer.body).contains("check-and-set"));
}

fn real_client(addr: String) -> VaultClient {
    let mut c = config(token_auth(), None);
    c.addr = addr;
    c.timeout = Duration::from_millis(200);
    VaultClient::new(&c, Rc::new(UreqTransport::new(&c).unwrap()))
}

#[test]
fn unreachable_is_unavailable_within_timeout() {
    let closed = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let started = Instant::now();
    let err = real_client(format!("http://127.0.0.1:{closed}"))
        .call(get("sys/health"))
        .unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
    assert!(started.elapsed() < Duration::from_secs(2));

    // Accepts the connection, never answers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let started = Instant::now();
    let err = real_client(format!("http://127.0.0.1:{port}"))
        .call(get("sys/health"))
        .unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    drop(silent);
}

#[test]
fn a_missing_ca_bundle_names_the_variable() {
    let mut c = config(token_auth(), None);
    c.cacert = Some(PathBuf::from("/nonexistent/ca.pem"));
    match UreqTransport::new(&c) {
        Err(SecretsError::Invalid(m)) => {
            assert!(m.contains("SPEEDYSPEC_SECRETS_VAULT_CACERT"), "{m}")
        }
        Err(other) => panic!("expected Invalid, got {other:?}"),
        Ok(_) => panic!("expected Invalid, got a transport"),
    }
}

/// Answers one HTTP request on a loopback port with `response`, then closes. Returns the port.
fn serve_once(response: Vec<u8>) -> u16 {
    use std::io::Read;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut seen = Vec::new();
            let mut buf = [0u8; 4096];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => seen.extend_from_slice(&buf[..n]),
                }
            }
            let _ = stream.write_all(&response);
        }
    });
    port
}

#[test]
fn redirects_are_never_followed() {
    // Where a redirect would send the token: count anything that connects.
    let elsewhere = TcpListener::bind("127.0.0.1:0").unwrap();
    let elsewhere_port = elsewhere.local_addr().unwrap().port();
    elsewhere.set_nonblocking(true).unwrap();
    let port = serve_once(
        format!(
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{elsewhere_port}/v1/x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes(),
    );
    let err = real_client(format!("http://127.0.0.1:{port}"))
        .call(get("x"))
        .unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
    assert_no_secrets(&err);
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        elsewhere.accept().is_err(),
        "the client followed the redirect (and sent the token)"
    );
}

#[test]
fn post_bodies_are_allocated_once() {
    #[derive(serde::Serialize)]
    struct Login<'a> {
        secret_id: &'a str,
    }
    let long = "s".repeat(10_000);
    let req = VaultRequest::post("auth/approle/login", &Login { secret_id: &long });
    let body = req.body.as_ref().unwrap();
    assert_eq!(
        body.capacity(),
        body.len(),
        "a body that grew left unwiped copies behind"
    );
}

#[test]
fn answers_are_read_into_one_allocation() {
    use speedyspec_secrets_vault::client::Method;
    use speedyspec_secrets_vault::transport::{RESPONSE_LIMIT, VaultTransport};
    let body = format!("{{\"data\":\"{}\"}}", "k".repeat(50_000));
    let port = serve_once(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    );
    let mut c = config(token_auth(), None);
    c.addr = format!("http://127.0.0.1:{port}");
    let transport = UreqTransport::new(&c).unwrap();
    let answer = transport
        .send(
            &VaultRequest::new(Method::Get, "x", None),
            Some(TOKEN),
            None,
        )
        .unwrap();
    assert_eq!(answer.body.len(), body.len());
    assert_eq!(
        answer.body.capacity(),
        RESPONSE_LIMIT + 1,
        "the answer buffer grew, leaving unwiped copies behind"
    );
}

#[test]
fn oversized_answers_are_refused() {
    use speedyspec_secrets_vault::transport::RESPONSE_LIMIT;
    let body = "x".repeat(RESPONSE_LIMIT + 10);
    let port = serve_once(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    );
    let err = real_client(format!("http://127.0.0.1:{port}"))
        .call(get("x"))
        .unwrap_err();
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
}

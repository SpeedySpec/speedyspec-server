//! The Serving controller: pause, release UDP, resume, wait idle, reload certificates, Alt-Svc.

mod support;

use std::net::{SocketAddr, TcpListener, UdpSocket};
use std::time::{Duration, Instant};

use salvo::prelude::*;
use speedyspec_server::listeners::{BoundTcp, BoundUdp};
use speedyspec_server::serving::{Serving, TCP_GRACE, UPGRADE_CLOSE_CODE, random_reset_key};

#[handler]
async fn ok(res: &mut Response) {
    res.render(Text::Plain("ok"));
}

#[handler]
async fn slow(res: &mut Response) {
    tokio::time::sleep(Duration::from_millis(1500)).await;
    res.render(Text::Plain("slow done"));
}

fn router() -> Router {
    Router::new()
        .get(ok)
        .push(Router::with_path("slow").get(slow))
        .push(Router::with_path("{**rest}").get(ok))
}

struct Setup {
    _dir: tempfile::TempDir,
    certs: support::certs::TestCerts,
    plain: SocketAddr,
    secure: SocketAddr,
    serving: Serving,
}

async fn setup(read_udp: bool, http3: bool) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let certs = support::certs::generate(dir.path());
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let secure = TcpListener::bind("127.0.0.1:0").unwrap();
    let (plain_addr, secure_addr) = (plain.local_addr().unwrap(), secure.local_addr().unwrap());
    let udp = if http3 {
        vec![BoundUdp {
            socket: UdpSocket::bind(secure_addr).unwrap(),
            tls: certs.tls.clone(),
        }]
    } else {
        vec![]
    };
    let serving = Serving::start(
        vec![
            BoundTcp {
                listener: plain,
                tls: None,
            },
            BoundTcp {
                listener: secure,
                tls: Some(certs.tls.clone()),
            },
        ],
        udp,
        router(),
        read_udp,
        &random_reset_key(),
    )
    .await
    .unwrap();
    Setup {
        _dir: dir,
        certs,
        plain: plain_addr,
        secure: secure_addr,
        serving,
    }
}

fn https(ca: &std::path::Path) -> reqwest::Client {
    let ca = reqwest::Certificate::from_pem(&std::fs::read(ca).unwrap()).unwrap();
    reqwest::Client::builder()
        .add_root_certificate(ca)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

async fn h1(addr: SocketAddr, path: &str) -> reqwest::Result<String> {
    let client = reqwest::Client::builder()
        .http1_only()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    client
        .get(format!("http://{addr}{path}"))
        .send()
        .await?
        .text()
        .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stop_then_resume_serves_again() {
    let s = setup(true, true).await;
    let h2c = reqwest::Client::builder()
        .http2_prior_knowledge()
        .build()
        .unwrap();
    assert_eq!(h1(s.plain, "/").await.unwrap(), "ok");
    assert_eq!(
        h2c.get(format!("http://{}/", s.plain))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(
        https(&s.certs.ca)
            .get(format!("https://localhost:{}/", s.secure.port()))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(support::h3::get(s.secure, &s.certs.ca, "/").await.2, b"ok");

    s.serving.stop_accepting().await;
    // TCP keeps being accepted (with `Connection: close`) for TCP_GRACE, then stops.
    tokio::time::sleep(TCP_GRACE + Duration::from_millis(200)).await;
    let plain = s.plain;
    let during = tokio::spawn(async move { h1(plain, "/").await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!during.is_finished(), "nothing is accepted while stopped");

    s.serving.resume().await.unwrap();
    assert_eq!(
        during.await.unwrap().unwrap(),
        "ok",
        "a connection made while stopped is served after resume"
    );
    assert_eq!(
        https(&s.certs.ca)
            .get(format!("https://localhost:{}/", s.secure.port()))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(support::h3::get(s.secure, &s.certs.ca, "/").await.2, b"ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn udp_waits_for_start_udp() {
    let s = setup(false, true).await;
    let early = support::h3::try_get(s.secure, &s.certs.ca, "/");
    assert!(
        tokio::time::timeout(Duration::from_millis(700), early)
            .await
            .is_err(),
        "no HTTP/3 before start_udp"
    );
    s.serving.start_udp().await.unwrap();
    s.serving.start_udp().await.unwrap();
    assert_eq!(support::h3::get(s.secure, &s.certs.ca, "/").await.2, b"ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inflight_request_finishes_after_stop() {
    let s = setup(true, false).await;
    let plain = s.plain;
    let pending = tokio::spawn(async move { h1(plain, "/slow").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.serving.stop_accepting().await;
    assert_eq!(pending.await.unwrap().unwrap(), "slow done");
    s.serving.wait_idle(Duration::from_secs(5)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn open_h3_connection_gets_upgrade_close_code() {
    let s = setup(true, true).await;
    let (_endpoint, connection) = support::h3::open(s.secure, &s.certs.ca).await;
    // Until the handshake is confirmed, QUIC may only send a bare transport close (RFC 9000 §10.2.3), so a
    // just-opened connection cannot carry the code yet.
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.serving.stop_accepting().await;
    match tokio::time::timeout(Duration::from_secs(5), connection.closed())
        .await
        .unwrap()
    {
        quinn::ConnectionError::ApplicationClosed(close) => {
            assert_eq!(close.error_code, UPGRADE_CLOSE_CODE.into())
        }
        other => panic!("expected the upgrading close, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn wait_idle_forces_close_after_timeout() {
    let s = setup(true, false).await;
    let plain = s.plain;
    let pending = tokio::spawn(async move { h1(plain, "/slow").await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    s.serving.stop_accepting().await;
    let started = Instant::now();
    s.serving.wait_idle(Duration::from_millis(1)).await;
    assert!(
        started.elapsed() < TCP_GRACE + Duration::from_millis(1200),
        "{:?}",
        started.elapsed()
    );
    assert!(
        pending.await.unwrap().is_err(),
        "the slow request was cut off"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reload_certs_serves_new_certificate() {
    let s = setup(true, true).await;
    let first_ca = s.certs.ca.clone();
    let first = std::fs::read(&first_ca).unwrap();
    let url = format!("https://localhost:{}/", s.secure.port());
    assert!(https(&first_ca).get(&url).send().await.is_ok());

    let next = support::certs::generate(s.certs.ca.parent().unwrap());
    assert_ne!(std::fs::read(&next.ca).unwrap(), first);
    assert!(
        https(&next.ca).get(&url).send().await.is_err(),
        "still the old certificate before the reload"
    );
    s.serving.reload_certs().await.unwrap();
    assert_eq!(
        https(&next.ca)
            .get(&url)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
    assert_eq!(support::h3::get(s.secure, &next.ca, "/").await.2, b"ok");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bad_cert_keeps_old() {
    let s = setup(true, true).await;
    let url = format!("https://localhost:{}/", s.secure.port());
    std::fs::write(&s.certs.tls.cert, "not a certificate").unwrap();
    assert!(s.serving.reload_certs().await.is_err());
    assert_eq!(
        https(&s.certs.ca)
            .get(&url)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn alt_svc_on_tls_with_http3_only() {
    let with = setup(true, true).await;
    let response = https(&with.certs.ca)
        .get(format!("https://localhost:{}/", with.secure.port()))
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.headers()["alt-svc"],
        format!("h3=\":{}\"; ma=86400", with.secure.port())
    );
    let plain = reqwest::get(format!("http://{}/", with.plain))
        .await
        .unwrap();
    assert!(plain.headers().get("alt-svc").is_none());

    let without = setup(true, false).await;
    let response = https(&without.certs.ca)
        .get(format!("https://localhost:{}/", without.secure.port()))
        .send()
        .await
        .unwrap();
    assert!(response.headers().get("alt-svc").is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn draining_answers_http1_with_connection_close() {
    let s = setup(true, false).await;
    s.serving.stop_accepting().await;
    let client = reqwest::Client::builder().http1_only().build().unwrap();
    let response = client
        .get(format!("http://{}/", s.plain))
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()["connection"], "close");
}

/// A UDP relay between one client and `upstream` that can drop every reply: a lost packet on demand.
struct LossyRelay {
    addr: SocketAddr,
    drop_replies: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl LossyRelay {
    async fn start(upstream: SocketAddr) -> LossyRelay {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let front = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let back = Arc::new(tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap());
        back.connect(upstream).await.unwrap();
        let addr = front.local_addr().unwrap();
        let drop_replies = Arc::new(AtomicBool::new(false));
        let client: Arc<std::sync::Mutex<Option<SocketAddr>>> = Arc::default();
        {
            let (front, back, client) = (front.clone(), back.clone(), client.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                while let Ok((n, from)) = front.recv_from(&mut buf).await {
                    *client.lock().unwrap() = Some(from);
                    let _ = back.send(&buf[..n]).await;
                }
            });
        }
        {
            let drop_replies = drop_replies.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                while let Ok(n) = back.recv(&mut buf).await {
                    let to = *client.lock().unwrap();
                    if let Some(to) = to
                        && !drop_replies.load(Ordering::SeqCst)
                    {
                        let _ = front.send_to(&buf[..n], to).await;
                    }
                }
            });
        }
        LossyRelay { addr, drop_replies }
    }

    fn drop_replies(&self, on: bool) {
        self.drop_replies
            .store(on, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A generation's upgrade close can be lost (or leave too late, from the throwaway socket). The client's next packet
/// then reaches the next generation on the shared socket, which must answer with a stateless reset the client
/// accepts (RFC 9000 §10.3), so the client reconnects at once instead of waiting out its idle timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn next_generation_resets_a_connection_whose_upgrade_close_was_lost() {
    let dir = tempfile::tempdir().unwrap();
    let certs = support::certs::generate(dir.path());
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    // What the keeper hands every generation.
    let key = random_reset_key();
    let generation = |read_udp: bool| {
        let udp = vec![BoundUdp {
            socket: socket.try_clone().unwrap(),
            tls: certs.tls.clone(),
        }];
        Serving::start(vec![], udp, router(), read_udp, &key)
    };
    let old = generation(true).await.unwrap();
    let new = generation(false).await.unwrap();
    let relay = LossyRelay::start(addr).await;
    let (_endpoint, connection) = support::h3::open(relay.addr, &certs.ca).await;
    // Let the handshake be confirmed, so the connection is in its 1-RTT keys.
    tokio::time::sleep(Duration::from_millis(300)).await;

    relay.drop_replies(true);
    old.stop_accepting().await;
    new.start_udp().await.unwrap();
    relay.drop_replies(false);

    let (mut send, _recv) = connection.open_bi().await.unwrap();
    let _ = send.write_all(&[0u8; 256]).await;
    let closed = tokio::time::timeout(Duration::from_secs(5), connection.closed())
        .await
        .expect("the client learns the connection is gone well before its idle timeout");
    assert!(
        matches!(closed, quinn::ConnectionError::Reset),
        "expected a stateless reset, got {closed:?}"
    );
}

/// The connection ID in the first long-header packet `upstream` sends back: one it issued.
async fn issued_connection_id(addr: SocketAddr, ca: &std::path::Path) -> Vec<u8> {
    let front = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let back = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    back.connect(addr).await.unwrap();
    let relay = front.local_addr().unwrap();
    let client = tokio::spawn({
        let ca = ca.to_path_buf();
        async move { support::h3::try_get(relay, &ca, "/").await }
    });
    let mut buf = vec![0u8; 65536];
    let (n, _) = front.recv_from(&mut buf).await.unwrap();
    back.send(&buf[..n]).await.unwrap();
    let n = back.recv(&mut buf).await.unwrap();
    client.abort();
    // Long header: flags, version (4), DCID length and DCID, SCID length and SCID (RFC 9000 §17.2).
    assert!(buf[0] & 0x80 != 0, "a long-header reply");
    let dcid_len = buf[5] as usize;
    let scid_at = 6 + dcid_len;
    let scid_len = buf[scid_at] as usize;
    assert!(n > scid_at + scid_len);
    buf[scid_at + 1..scid_at + 1 + scid_len].to_vec()
}

/// A released generation stops reading the shared socket. After `rebind`, quinn keeps reading the previous socket
/// until traffic arrives on the new one; an endpoint still reading it would take the next generation's packets and,
/// sharing its keys, reset its connections. The probe is a short-header packet for a connection ID the shared key
/// vouches for but no endpoint knows: only an endpoint still reading the socket answers it, with a stateless reset.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn released_generation_stops_reading_the_shared_socket() {
    let dir = tempfile::tempdir().unwrap();
    let certs = support::certs::generate(dir.path());
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let addr = socket.local_addr().unwrap();
    let key = random_reset_key();
    let old = Serving::start(
        vec![],
        vec![BoundUdp {
            socket: socket.try_clone().unwrap(),
            tls: certs.tls.clone(),
        }],
        router(),
        true,
        &key,
    )
    .await
    .unwrap();
    // A connection ID under the same key, from another endpoint on another socket.
    let other_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    let other_addr = other_socket.local_addr().unwrap();
    let other = Serving::start(
        vec![],
        vec![BoundUdp {
            socket: other_socket,
            tls: certs.tls.clone(),
        }],
        router(),
        true,
        &key,
    )
    .await
    .unwrap();
    let cid = issued_connection_id(other_addr, &certs.ca).await;
    other.stop_accepting().await;

    let probe = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let mut packet = vec![0x40];
    packet.extend_from_slice(&cid);
    packet.extend(std::iter::repeat_n(0x5a, 64));
    let mut buf = vec![0u8; 2048];
    // Before the release, the old generation answers the probe.
    probe.send_to(&packet, addr).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), probe.recv_from(&mut buf))
        .await
        .expect("a reading endpoint answers with a stateless reset")
        .unwrap();

    // A handshake the old generation never hears back on keeps its endpoint alive after the release (its close
    // lingers for 3 × PTO, about 3 s without an RTT sample), as a busy generation's always is.
    let relay = LossyRelay::start(addr).await;
    relay.drop_replies(true);
    let (relay_addr, ca) = (relay.addr, certs.ca.clone());
    let stuck = tokio::spawn(async move { support::h3::try_get(relay_addr, &ca, "/").await });
    tokio::time::sleep(Duration::from_millis(200)).await;

    old.stop_accepting().await;
    // Past quinn's minimum interval between two stateless resets.
    tokio::time::sleep(Duration::from_millis(50)).await;
    probe.send_to(&packet, addr).await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(700), probe.recv_from(&mut buf))
            .await
            .is_err(),
        "the released generation still reads the shared socket"
    );
    stuck.abort();
}

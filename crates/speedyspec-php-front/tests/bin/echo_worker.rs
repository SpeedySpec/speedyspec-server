//! A stand-in for `speedyspec-php-runtime worker --spec-stdin`: reads its spec from standard input, sets the spec's
//! environment as the real worker does, serves FastCGI on the spec's socket one request at a time, and answers each
//! request with a JSON line (its pid, argv, environment and params) followed by the request body as received.
//!
//! A request with the param `ECHO_SLEEP_MS` waits that long before answering; one with `ECHO_NO_READ` answers without
//! reading its body; one with `ECHO_HEADERS` adds its lines (`Name: value`, one per line) to the answer's head; one
//! with `ECHO_REPORT` (`memory=… requests=… poisoned=… [next_cron=…]`) sends that after-request report, as a worker
//! does, on stderr before it ends the request. The JSON line also names the worker's socket file (`socket`), whose
//! name is its pool's (`hub-0.sock`, `probe-1.sock`).
//!
//! A hub worker (its spec names no site directory) whose environment names `ECHO_HUB_SCRIPT` (a directory) is a
//! scripted hub for requests carrying a front proof: it checks the proof under `SPEEDYSPEC_FRONT_KEY` (a bad one is
//! WordPress's 404 `rest_no_route`), logs the request to `hub-log`, and answers the admit request from `admit.json`
//! (signing the assertion it names), a launch from `launch.json`, and a link with 204. See `tests/admit.rs`.
//!
//! A worker whose spec holds the front key (a hub or lane worker the front started) checks each request's hop tag as
//! the real worker does (`HopGuard`), and answers one without a good tag 403 `ss_front_hop_refused`, closing the
//! connection.
//!
//! A worker whose spec names a site directory appends a line to `{site_dir}/echo-boots` as it starts, and exits at
//! once if `{site_dir}/echo-exit-at-boot` exists (a member's environment is built by the front alone, so a marker
//! file is how a test tells one member's workers to fail).
//!
//! Cargo also runs this as a test, with no arguments: it then does nothing.

use std::io::Read;
use std::os::unix::net::UnixListener;
use std::time::Duration;

use speedyspec_fastcgi::Responder;
use speedyspec_runtime_contract::WorkerSpec;

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).map(String::as_str) != Some("worker") {
        return;
    }
    let mut json = String::new();
    std::io::stdin()
        .read_to_string(&mut json)
        .expect("the spec on stdin");
    let spec: WorkerSpec = serde_json::from_str(&json).expect("a worker spec");
    let started_by = std::env::var(speedyspec_front_wire::process::PARENT_PID_ENV).ok();
    if let Some(site) = &spec.site_dir {
        use std::io::Write;
        if let Ok(mut boots) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(site.join("echo-boots"))
        {
            let _ = writeln!(boots, "{}", std::process::id());
        }
        if site.join("echo-exit-at-boot").exists() {
            std::process::exit(1);
        }
    }
    for (key, value) in &spec.env {
        // SAFETY: single-threaded, before anything else runs.
        unsafe { std::env::set_var(key, value) };
    }
    exit_with_parent(started_by);
    // As the real worker: one a front started with its key (a hub or lane worker) serves tagged requests alone.
    let mut hop = speedyspec_php_front::HopGuard::from_env(&spec.env, &spec.socket)
        .expect("a well-formed front key");
    let _ = std::fs::remove_file(&spec.socket);
    let listener = UnixListener::bind(&spec.socket).expect("binding the worker socket");
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let mut responder = Responder::new(stream);
        while let Ok(Some(head)) = responder.next_request() {
            let no_read = head.params.iter().any(|(k, _)| k == b"ECHO_NO_READ");
            let mut body = Vec::new();
            let mut buf = [0u8; 8192];
            if !no_read {
                loop {
                    match responder.read_stdin(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => body.extend_from_slice(&buf[..n]),
                    }
                }
            }
            let mut params: Vec<(String, String)> = head
                .params
                .iter()
                .map(|(k, v)| {
                    (
                        String::from_utf8_lossy(k).into_owned(),
                        String::from_utf8_lossy(v).into_owned(),
                    )
                })
                .collect();
            if let Some(hop) = &mut hop
                && !hop.admit(&mut params)
            {
                let refused = b"Status: 403 Forbidden\r\nContent-Type: application/json\r\n\r\n{\"code\":\"ss_front_hop_refused\"}";
                let _ = responder.write_stdout(refused);
                let _ = responder.end_request(0);
                break;
            }
            if let Some((_, ms)) = params.iter().find(|(k, _)| k == "ECHO_SLEEP_MS") {
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
            }
            if spec.site_dir.is_none()
                && let Some(script) = std::env::var_os("ECHO_HUB_SCRIPT")
                && params.iter().any(|(k, _)| k == "SPEEDYSPEC_FRONT_PROOF")
            {
                let out = hub::answer(std::path::Path::new(&script), &params, &body);
                if responder.write_stdout(&out).is_err() || responder.end_request(0).is_err() {
                    break;
                }
                if !head.keep_conn {
                    break;
                }
                continue;
            }
            let env: Vec<(String, String)> = std::env::vars().collect();
            let line = serde_json::json!({
                "pid": std::process::id(),
                "argv": argv,
                "env": env,
                "params": params,
                "socket": spec.socket.file_name().map(|name| name.to_string_lossy().into_owned()),
            });
            let mut out = Vec::new();
            if let Some((_, headers)) = params.iter().find(|(k, _)| k == "ECHO_HEADERS") {
                for line in headers.lines() {
                    out.extend_from_slice(line.as_bytes());
                    out.extend_from_slice(b"\r\n");
                }
            }
            out.extend_from_slice(b"Content-Type: application/json\r\n\r\n");
            out.extend_from_slice(line.to_string().as_bytes());
            out.push(b'\n');
            out.extend_from_slice(&body);
            let report = params
                .iter()
                .find(|(k, _)| k == "ECHO_REPORT")
                .map(|(_, report)| {
                    let mut record = speedyspec_runtime_contract::REPORT_PREFIX.to_vec();
                    record.extend_from_slice(report.as_bytes());
                    record
                });
            if responder.write_stdout(&out).is_err()
                || report.is_some_and(|report| responder.write_stderr(&report).is_err())
                || responder.end_request(0).is_err()
            {
                break;
            }
            if !head.keep_conn {
                break;
            }
        }
    }
}

/// Exits when the process that started this one is gone, as the real worker does: at once when the starter it names
/// is gone already.
fn exit_with_parent(started_by: Option<String>) {
    // SAFETY: getppid has no preconditions.
    let current = unsafe { libc::getppid() };
    let parent = speedyspec_front_wire::process::expected_parent(started_by.as_deref(), current);
    if current != parent {
        std::process::exit(0);
    }
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(200));
            // SAFETY: as above.
            if unsafe { libc::getppid() } != parent {
                std::process::exit(0);
            }
        }
    });
}

/// The scripted hub.
mod hub {
    use std::io::Write;
    use std::path::Path;

    use speedyspec_front_wire::{ProofClaims, Purpose, launch_associated_data};
    use speedyspec_jws::{
        ASSERTION_CONTEXT, FRONT_PROOF_CONTEXT, Hs256, LAUNCH_SEAL_CONTEXT, Sealer,
        member_assertion_secret,
    };

    fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn key() -> Vec<u8> {
        let hex = std::env::var("SPEEDYSPEC_FRONT_KEY").unwrap_or_default();
        (0..hex.len() / 2)
            .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
            .collect()
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    fn cgi(status: u16, headers: &[(String, String)], body: &str) -> Vec<u8> {
        let mut out = format!("Status: {status}\r\n");
        for (name, value) in headers {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
        out.push_str("\r\n");
        out.push_str(body);
        out.into_bytes()
    }

    fn script(dir: &Path, name: &str) -> serde_json::Value {
        std::fs::read_to_string(dir.join(name))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(serde_json::Value::Null)
    }

    /// The scripted answer to a proven request.
    pub fn answer(dir: &Path, params: &[(String, String)], body: &[u8]) -> Vec<u8> {
        let key = key();
        let proof = param(params, "SPEEDYSPEC_FRONT_PROOF").unwrap_or("");
        let Some(claims) = Hs256::derive(&key, FRONT_PROOF_CONTEXT)
            .verify::<ProofClaims>(proof, 512)
            .ok()
            .filter(|claims| key.len() == 32 && claims.fresh_at(now()))
        else {
            return cgi(404, &[], r#"{"code":"rest_no_route"}"#);
        };
        // As the hub does: a proof is good for its own hop alone.
        let uri = param(params, "REQUEST_URI").unwrap_or("");
        let admitting = param(params, "SPEEDYSPEC_ADMIT") == Some("1");
        let hop = if admitting {
            Purpose::Admit
        } else if uri.ends_with("/launch") {
            Purpose::Launch
        } else {
            Purpose::Link
        };
        if claims.purpose != hop {
            return cgi(404, &[], r#"{"code":"rest_no_route"}"#);
        }
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("hub-log"))
        {
            let line = serde_json::json!({
                "params": params,
                "body": String::from_utf8_lossy(body),
                "claims": claims,
            });
            let _ = writeln!(log, "{line}");
        }
        let headers = |answer: &serde_json::Value| -> Vec<(String, String)> {
            serde_json::from_value(answer["headers"].clone()).unwrap_or_default()
        };
        if param(params, "SPEEDYSPEC_ADMIT") == Some("1") {
            let admit = script(dir, "admit.json");
            let mut out = headers(&admit);
            let decision = &admit["decision"];
            if let Some(claims) = decision.get("claims") {
                let mut claims = claims.clone();
                claims["iss"] = std::env::var("SPEEDYSPEC_INSTALLATION_ID")
                    .unwrap_or_default()
                    .into();
                claims["iat"] = now().into();
                claims["exp"] = (now() + 30).into();
                claims["jti"] = "j".into();
                // Signed under the installation's own secret (P34), or under `signed_for` to forge one.
                let signer = decision
                    .get("signed_for")
                    .and_then(|v| v.as_str())
                    .or_else(|| claims["aud"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let secret = member_assertion_secret(&key, &signer);
                let assertion = Hs256::derive(secret.as_slice(), ASSERTION_CONTEXT).sign(&claims);
                let mut header = serde_json::json!({
                    "kind": "database",
                    "installation": decision["installation"],
                    "revision": decision["revision"],
                    "assertion": assertion,
                });
                if let Some(origin) = decision.get("hub_rest_origin") {
                    header["hub_rest_origin"] = origin.clone();
                }
                out.push(("X-SS-Admit".into(), header.to_string()));
            } else if !decision.is_null() {
                out.push(("X-SS-Admit".into(), decision.to_string()));
            }
            let status = admit["status"].as_u64().unwrap_or(204) as u16;
            return cgi(status, &out, admit["body"].as_str().unwrap_or(""));
        }
        if uri.ends_with("/launch") {
            let mut launch = script(dir, "launch.json");
            let status = launch["status"].as_u64().unwrap_or(200) as u16;
            // The password is sealed to the launch proof (P32), or to `seal_jti` to forge one.
            let jti = launch["seal_jti"]
                .as_str()
                .map_or(claims.jti.clone(), str::to_owned);
            if let Some(password) = launch["body"]
                .as_object_mut()
                .and_then(|body| body.remove("password"))
            {
                let sealed = Sealer::derive(&key, LAUNCH_SEAL_CONTEXT)
                    .seal(
                        password.as_str().unwrap_or("").as_bytes(),
                        &launch_associated_data(claims.site, &jti),
                    )
                    .unwrap();
                launch["body"]["sealed_password"] = sealed.into();
            }
            let body = match &launch["body"] {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            return cgi(status, &headers(&launch), &body);
        }
        if uri.contains("/links/") {
            return cgi(204, &[], "");
        }
        cgi(404, &[], r#"{"code":"rest_no_route"}"#)
    }
}

//! A stand-in for `speedyspec-php-runtime worker --spec-stdin`: reads its spec from standard input, sets the spec's
//! environment as the real worker does, serves FastCGI on the spec's socket one request at a time, and answers each
//! request with a JSON line (its pid, argv, environment and params) followed by the request body as received.
//!
//! A request with the param `ECHO_SLEEP_MS` waits that long before answering; one with `ECHO_NO_READ` answers without
//! reading its body.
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
    exit_with_parent();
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
            let params: Vec<(String, String)> = head
                .params
                .iter()
                .map(|(k, v)| {
                    (
                        String::from_utf8_lossy(k).into_owned(),
                        String::from_utf8_lossy(v).into_owned(),
                    )
                })
                .collect();
            if let Some((_, ms)) = params.iter().find(|(k, _)| k == "ECHO_SLEEP_MS") {
                std::thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
            }
            let env: Vec<(String, String)> = std::env::vars().collect();
            let line = serde_json::json!({
                "pid": std::process::id(),
                "argv": argv,
                "env": env,
                "params": params,
            });
            let mut out = b"Content-Type: application/json\r\n\r\n".to_vec();
            out.extend_from_slice(line.to_string().as_bytes());
            out.push(b'\n');
            out.extend_from_slice(&body);
            if responder.write_stdout(&out).is_err() || responder.end_request(0).is_err() {
                break;
            }
            if !head.keep_conn {
                break;
            }
        }
    }
}

/// Exits when the process that started this one is gone.
fn exit_with_parent() {
    // SAFETY: getppid has no preconditions.
    let parent = unsafe { libc::getppid() };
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

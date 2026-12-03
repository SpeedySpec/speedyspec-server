//! Sending a scenario's request: over HTTP to a site (stock WordPress in Docker, or anything behind a front), or over
//! FastCGI straight to a PHP runtime worker's socket.
//!
//! Pattern: Strategy ([`Target`], with [`HttpTarget`] and [`FastCgiTarget`]).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use speedyspec_fastcgi::{BeginRequest, ROLE_RESPONDER, Record, RecordType, encode_pairs};

/// How long one request may take.
const DEADLINE: Duration = Duration::from_secs(60);

/// One request: the path from the site root, the query string (without `?`), headers and body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// The path and query, as sent on the request line.
    pub fn uri(&self) -> String {
        if self.query.is_empty() {
            self.path.clone()
        } else {
            format!("{}?{}", self.path, self.query)
        }
    }
}

/// One answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// The first header named `name`, case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Every header named `name`.
    pub fn headers_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers
            .iter()
            .filter(move |(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Where requests go.
pub trait Target {
    fn send(&self, request: &Request) -> Result<Response, String>;
}

/// A target from its command-line form: `http://host:port` or `fastcgi:<socket>?script=<SCRIPT_FILENAME>`.
pub fn parse_target(text: &str) -> Result<Box<dyn Target>, String> {
    if text.starts_with("http://") {
        return Ok(Box::new(HttpTarget::new(text)?));
    }
    if let Some(rest) = text.strip_prefix("fastcgi:") {
        let (socket, script) = rest
            .split_once("?script=")
            .ok_or_else(|| format!("{text}: a FastCGI target needs ?script=<SCRIPT_FILENAME>"))?;
        return Ok(Box::new(FastCgiTarget {
            socket: PathBuf::from(socket),
            script: PathBuf::from(script),
        }));
    }
    Err(format!(
        "{text}: not a target (http://host:port or fastcgi:<socket>?script=<file>)"
    ))
}

/// Plain HTTP/1.0 to `host:port`, one connection per request (HTTP/1.0, so the body is never chunked).
pub struct HttpTarget {
    host: String,
}

impl HttpTarget {
    /// `url` is `http://host[:port]`, without a path.
    pub fn new(url: &str) -> Result<HttpTarget, String> {
        let rest = url
            .strip_prefix("http://")
            .ok_or_else(|| format!("{url}: only http:// is supported"))?;
        let host = rest.trim_end_matches('/');
        if host.is_empty() || host.contains('/') {
            return Err(format!("{url}: give the site root, without a path"));
        }
        Ok(HttpTarget {
            host: host.to_owned(),
        })
    }
}

impl Target for HttpTarget {
    fn send(&self, request: &Request) -> Result<Response, String> {
        let addr = if self.host.contains(':') {
            self.host.clone()
        } else {
            format!("{}:80", self.host)
        };
        let mut stream = TcpStream::connect(&addr).map_err(|e| format!("{addr}: {e}"))?;
        stream.set_read_timeout(Some(DEADLINE)).ok();
        stream.set_write_timeout(Some(DEADLINE)).ok();
        let mut head = format!("{} {} HTTP/1.0\r\n", request.method, request.uri());
        if !request
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("host"))
        {
            head.push_str(&format!("Host: {}\r\n", self.host));
        }
        for (name, value) in &request.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", request.body.len()));
        stream
            .write_all(head.as_bytes())
            .and_then(|()| stream.write_all(&request.body))
            .map_err(|e| format!("{addr}: {e}"))?;
        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .map_err(|e| format!("{addr}: {e}"))?;
        parse_http(&raw)
    }
}

fn split_head(raw: &[u8]) -> (&[u8], &[u8]) {
    match raw.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(at) => (&raw[..at], &raw[at + 4..]),
        None => (raw, &[]),
    }
}

fn header_lines(head: &str) -> Vec<(String, String)> {
    head.lines()
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect()
}

/// An HTTP/1.x answer: status line, headers, body.
pub fn parse_http(raw: &[u8]) -> Result<Response, String> {
    let (head, body) = split_head(raw);
    let head = String::from_utf8_lossy(head);
    let (status_line, rest) = head.split_once("\r\n").unwrap_or((&head, ""));
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("not an HTTP answer: {status_line:?}"))?;
    Ok(Response {
        status,
        headers: header_lines(rest),
        body: body.to_vec(),
    })
}

/// A CGI answer, as a FastCGI worker prints it: headers (a `Status:` among them, else 200), then the body.
pub fn parse_cgi(raw: &[u8]) -> Response {
    let (head, body) = split_head(raw);
    let mut headers = header_lines(&String::from_utf8_lossy(head));
    let status = headers
        .iter()
        .position(|(k, _)| k.eq_ignore_ascii_case("status"))
        .map(|at| headers.remove(at).1)
        .and_then(|s| s.split_whitespace().next()?.parse().ok())
        .unwrap_or(200);
    Response {
        status,
        headers,
        body: body.to_vec(),
    }
}

/// FastCGI straight to a worker's socket, every request for `script`.
pub struct FastCgiTarget {
    pub socket: PathBuf,
    pub script: PathBuf,
}

const REQUEST_ID: u16 = 1;
const CHUNK: usize = 65535;

fn records(kind: RecordType, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in content.chunks(CHUNK) {
        out.extend(Record::new(kind, REQUEST_ID, chunk.to_vec()).encode());
    }
    out.extend(Record::new(kind, REQUEST_ID, Vec::new()).encode());
    out
}

impl FastCgiTarget {
    fn params(&self, request: &Request) -> Vec<(String, String)> {
        let script = self.script.display().to_string();
        let root = self
            .script
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let mut params = vec![
            ("GATEWAY_INTERFACE".into(), "CGI/1.1".into()),
            ("SERVER_PROTOCOL".into(), "HTTP/1.1".into()),
            ("REQUEST_METHOD".into(), request.method.clone()),
            ("SCRIPT_FILENAME".into(), script),
            ("SCRIPT_NAME".into(), "/index.php".into()),
            ("DOCUMENT_ROOT".into(), root),
            ("REQUEST_URI".into(), request.uri()),
            ("QUERY_STRING".into(), request.query.clone()),
            ("SERVER_NAME".into(), "localhost".into()),
            ("SERVER_PORT".into(), "80".into()),
            ("REMOTE_ADDR".into(), "127.0.0.1".into()),
            ("CONTENT_LENGTH".into(), request.body.len().to_string()),
        ];
        let mut host = false;
        for (name, value) in &request.headers {
            if name.eq_ignore_ascii_case("content-type") {
                params.push(("CONTENT_TYPE".into(), value.clone()));
                continue;
            }
            host |= name.eq_ignore_ascii_case("host");
            let key = format!("HTTP_{}", name.to_ascii_uppercase().replace('-', "_"));
            params.push((key, value.clone()));
        }
        if !host {
            params.push(("HTTP_HOST".into(), "localhost".into()));
        }
        params
    }
}

impl Target for FastCgiTarget {
    fn send(&self, request: &Request) -> Result<Response, String> {
        let where_ = self.socket.display().to_string();
        let mut stream = UnixStream::connect(&self.socket).map_err(|e| format!("{where_}: {e}"))?;
        stream.set_read_timeout(Some(DEADLINE)).ok();
        stream.set_write_timeout(Some(DEADLINE)).ok();
        let mut out = Record::new(
            RecordType::BeginRequest,
            REQUEST_ID,
            BeginRequest {
                role: ROLE_RESPONDER,
                keep_conn: false,
            }
            .encode()
            .to_vec(),
        )
        .encode();
        out.extend(records(
            RecordType::Params,
            &encode_pairs(&self.params(request)),
        ));
        out.extend(records(RecordType::Stdin, &request.body));
        stream
            .write_all(&out)
            .map_err(|e| format!("{where_}: {e}"))?;
        let mut stdout = Vec::new();
        loop {
            let record = Record::read_from(&mut stream)
                .map_err(|e| format!("{where_}: {e}"))?
                .ok_or_else(|| format!("{where_}: the worker closed before ending the request"))?;
            match record.kind {
                RecordType::Stdout => stdout.extend_from_slice(&record.content),
                RecordType::EndRequest => break,
                _ => {}
            }
        }
        Ok(parse_cgi(&stdout))
    }
}

//! The web server's side: the listening socket, and FastCGI on each connection it accepts.
//!
//! One request at a time per connection, as PHP-FPM serves them: `FCGI_MPXS_CONNS` is answered `0`, and a
//! `BEGIN_REQUEST` for a second request while one is open is refused with `FCGI_CANT_MPX_CONN`. Many connections are
//! served at once, each on its own task.
//!
//! Two doors lead in ([`Door`]): the main socket, for the web server, whose every `SPEEDYSPEC_*` param but the mount
//! is stripped; and the internal socket, for speedyspec-server's own calls, whose lane param
//! ([`speedyspec_front_wire::server::LANE_PARAM`]) is read before the same stripping. A client of the main socket
//! cannot name a lane: its lane param is stripped like any other reserved param. Only the internal socket may carry
//! an empty `REMOTE_ADDR`, which the hub reads as the server's own call: on the main socket a missing or empty one
//! becomes `0.0.0.0` ([`crate::public_remote_addr`]).
//!
//! The internal socket's `0600` mode keeps other users out, not member code, which runs as the same OS user. So the
//! internal door serves only calls that carry speedyspec-server's tag ([`InternalGuard`]); it checks the tag before
//! it reads the lane or lets an empty `REMOTE_ADDR` through, and answers anything else with a 403 and closes.

use std::io;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bytes::Bytes;
use speedyspec_fastcgi::{
    BeginRequest, EndRequest, Event, MAX_CONTENT, ROLE_RESPONDER, Record, RecordType, decode_pairs,
    encode_pairs,
};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc};

use speedyspec_front_wire::server::{LANE_PARAM, Lane};

use crate::hop::InternalGuard;
use crate::proxy::Proxy;
use crate::settings::Listen;
use crate::{FrontError, public_remote_addr, strip_reserved};

/// `FCGI_CANT_MPX_CONN`.
const CANT_MPX_CONN: u8 = 1;
/// `FCGI_UNKNOWN_ROLE`.
const UNKNOWN_ROLE: u8 = 3;
/// The most params bytes one request may send: a client sending more is cut off.
const MAX_PARAMS: usize = 1024 * 1024;
/// Body chunks held between the client and the worker before the client is read no further.
const BODY_CHUNKS: usize = 8;

pub(crate) type Reader = Box<dyn AsyncRead + Send + Unpin>;
pub(crate) type Writer = Box<dyn AsyncWrite + Send + Unpin>;

/// The front's listening socket. A Unix socket's file is removed when dropped.
pub(crate) enum Listener {
    Unix(tokio::net::UnixListener, PathBuf),
    Tcp(tokio::net::TcpListener),
}

impl Listener {
    /// Binds `listen`, `spec_socket` standing for [`Listen::SpecSocket`]. A Unix socket left by an earlier process is
    /// replaced; any other file at the path is refused.
    pub(crate) async fn bind(listen: &Listen, spec_socket: &Path) -> Result<Listener, FrontError> {
        let path = match listen {
            Listen::Tcp(addr) => {
                return tokio::net::TcpListener::bind(addr)
                    .await
                    .map(Listener::Tcp)
                    .map_err(|err| FrontError::Listen(format!("binding tcp:{addr}: {err}")));
            }
            Listen::Unix(path) => path.as_path(),
            Listen::SpecSocket => spec_socket,
        };
        let refused =
            |why: String| FrontError::Listen(format!("binding unix:{}: {why}", path.display()));
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_socket() => {
                std::fs::remove_file(path).map_err(|err| refused(err.to_string()))?;
            }
            Ok(_) => return Err(refused("the path is not a socket".into())),
            Err(_) => {}
        }
        let listener = tokio::net::UnixListener::bind(path)
            .map(|listener| Listener::Unix(listener, path.to_path_buf()))
            .map_err(|err| refused(err.to_string()))?;
        // Only this user may connect. That is not all a request needs: member PHP runs as this user too, so only the
        // internal socket carries an empty `REMOTE_ADDR`, and the hub's workers serve the front's tagged requests
        // alone (`crate::hop`). Dropping the listener on failure removes the socket.
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|err| refused(format!("making the socket private: {err}")))?;
        }
        Ok(listener)
    }

    /// The Unix socket's path.
    pub(crate) fn socket_path(&self) -> Option<&Path> {
        match self {
            Listener::Unix(_, path) => Some(path),
            Listener::Tcp(_) => None,
        }
    }

    /// The next connection, split for reading and writing.
    pub(crate) async fn accept(&self) -> io::Result<(Reader, Writer)> {
        Ok(match self {
            Listener::Unix(listener, _) => {
                let (stream, _) = listener.accept().await?;
                let (read, write) = stream.into_split();
                (Box::new(read), Box::new(write))
            }
            Listener::Tcp(listener) => {
                let (stream, _) = listener.accept().await?;
                let _ = stream.set_nodelay(true);
                let (read, write) = stream.into_split();
                (Box::new(read), Box::new(write))
            }
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Listener::Unix(_, path) = self {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Writes records to the client; shared by the request's answer and the management replies sent meanwhile.
struct Out(Mutex<Writer>);

impl Out {
    async fn send(&self, bytes: &[u8]) -> io::Result<()> {
        let mut writer = self.0.lock().await;
        writer.write_all(bytes).await?;
        writer.flush().await
    }

    async fn stream(&self, kind: RecordType, id: u16, data: &[u8]) -> io::Result<()> {
        let mut out = Vec::with_capacity(data.len() + 16);
        for chunk in data.chunks(MAX_CONTENT) {
            out.extend(Record::new(kind, id, chunk.to_vec()).encode());
        }
        self.send(&out).await
    }

    /// Ends request `id`: the closing empty `STDOUT`, then `END_REQUEST`.
    async fn end(&self, id: u16, end: EndRequest) -> io::Result<()> {
        let mut out = Record::new(RecordType::Stdout, id, Vec::new()).encode();
        out.extend(Record::new(RecordType::EndRequest, id, end.encode().to_vec()).encode());
        self.send(&out).await
    }

    /// Refuses request `id` with `protocol_status`.
    async fn refuse(&self, id: u16, protocol_status: u8) -> io::Result<()> {
        let end = EndRequest {
            app_status: 0,
            protocol_status,
        };
        self.send(&Record::new(RecordType::EndRequest, id, end.encode().to_vec()).encode())
            .await
    }

    /// Answers a management record (request id 0).
    async fn management(&self, record: &Record) -> io::Result<()> {
        let reply = match record.kind {
            RecordType::GetValues => {
                let answer: Vec<(&[u8], &[u8])> = decode_pairs(&record.content)?
                    .iter()
                    .filter(|(name, _)| name == b"FCGI_MPXS_CONNS")
                    .map(|_| (b"FCGI_MPXS_CONNS".as_slice(), b"0".as_slice()))
                    .collect();
                Record::new(RecordType::GetValuesResult, 0, encode_pairs(&answer))
            }
            other => Record::new(
                RecordType::UnknownType,
                0,
                vec![other.code(), 0, 0, 0, 0, 0, 0, 0],
            ),
        };
        self.send(&reply.encode()).await
    }
}

/// A request whose params have all arrived.
struct Head {
    id: u16,
    keep_conn: bool,
    params: Vec<(String, String)>,
}

/// How a request's body ended.
enum BodyEnd {
    /// The closing empty `STDIN`.
    Done,
    /// `ABORT_REQUEST`.
    Aborted,
    /// The client closed the connection.
    Closed,
}

/// The front's answer to a call on the internal socket without speedyspec-server's valid tag.
const INTERNAL_REFUSED: &[u8] = b"Status: 403 Forbidden\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{\"code\":\"ss_front_internal_refused\",\"message\":\"Only speedyspec-server may call here.\",\"data\":{\"status\":403}}";

/// Which socket a connection came in on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Door {
    /// The main socket: the web server's requests.
    Public,
    /// The internal socket: speedyspec-server's own calls, each on its lane's reserved hub worker.
    Internal,
}

/// The lane an internal call names; the calls lane when it names none the front knows.
fn lane_of(params: &[(String, String)]) -> Lane {
    params
        .iter()
        .rev()
        .find(|(name, _)| name == LANE_PARAM)
        .and_then(|(_, value)| Lane::parse(value))
        .unwrap_or(Lane::Calls)
}

/// Serves one client connection until it closes, or a request without `keep_conn` ends.
/// `guard` checks every request on the internal door; it is unused on the main one.
pub(crate) async fn serve(
    reader: Reader,
    writer: Writer,
    proxy: Arc<Proxy>,
    door: Door,
    guard: Option<Arc<InternalGuard>>,
) {
    let mut reader = BufReader::new(reader);
    let out = Out(Mutex::new(writer));
    while let Ok(Some(head)) = next_request(&mut reader, &out).await {
        match exchange(head, &mut reader, &out, &proxy, door, guard.as_deref()).await {
            Ok(true) => {}
            Ok(false) | Err(_) => break,
        }
    }
    let _ = out.0.lock().await.shutdown().await;
}

/// Reads records until a request's params are complete, answering management records meanwhile; `None` when the
/// client closes.
async fn next_request<R: AsyncRead + Unpin>(reader: &mut R, out: &Out) -> io::Result<Option<Head>> {
    let mut open: Option<(u16, bool)> = None;
    let mut params = Vec::new();
    loop {
        let Some(record) = Record::read_async(reader).await? else {
            return Ok(None);
        };
        if record.request_id == 0 {
            out.management(&record).await?;
            continue;
        }
        match record.kind {
            RecordType::BeginRequest => {
                if open.is_some_and(|(id, _)| id != record.request_id) {
                    out.refuse(record.request_id, CANT_MPX_CONN).await?;
                    continue;
                }
                let begin = BeginRequest::decode(&record.content)?;
                if begin.role != ROLE_RESPONDER {
                    out.refuse(record.request_id, UNKNOWN_ROLE).await?;
                    continue;
                }
                open = Some((record.request_id, begin.keep_conn));
                params.clear();
            }
            RecordType::Params => {
                let Some((id, keep_conn)) = open.filter(|(id, _)| *id == record.request_id) else {
                    continue;
                };
                if !record.content.is_empty() {
                    if params.len() + record.content.len() > MAX_PARAMS {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "the request's params are too large",
                        ));
                    }
                    params.extend_from_slice(&record.content);
                    continue;
                }
                let params = decode_pairs(&params)?
                    .into_iter()
                    .map(|(name, value)| {
                        (
                            String::from_utf8_lossy(&name).into_owned(),
                            String::from_utf8_lossy(&value).into_owned(),
                        )
                    })
                    .collect();
                return Ok(Some(Head {
                    id,
                    keep_conn,
                    params,
                }));
            }
            RecordType::AbortRequest if open.is_some_and(|(id, _)| id == record.request_id) => {
                open = None;
                params.clear();
                out.end(
                    record.request_id,
                    EndRequest {
                        app_status: 0,
                        protocol_status: 0,
                    },
                )
                .await?;
            }
            _ => {}
        }
    }
}

/// Proxies one request: its body to the worker as it arrives, the worker's answer back as it comes. `Ok(true)` when
/// the connection serves another request.
async fn exchange<R: AsyncRead + Unpin>(
    head: Head,
    reader: &mut R,
    out: &Out,
    proxy: &Proxy,
    door: Door,
    guard: Option<&InternalGuard>,
) -> io::Result<bool> {
    let Head {
        id,
        keep_conn,
        mut params,
    } = head;
    // First, before the lane or the address is read: only speedyspec-server's tagged calls pass the internal door. No
    // guard there (never, as the front starts) refuses every call.
    if door == Door::Internal && !guard.is_some_and(|guard| guard.admit(&mut params)) {
        crate::log("php_front_internal_refused", serde_json::json!({}));
        out.stream(RecordType::Stdout, id, INTERNAL_REFUSED).await?;
        out.end(
            id,
            EndRequest {
                app_status: 0,
                protocol_status: 0,
            },
        )
        .await?;
        return Ok(false);
    }
    // Read before stripping: on the main socket the lane param is a client's, and is stripped unread.
    let lane = (door == Door::Internal).then(|| lane_of(&params));
    strip_reserved(&mut params);
    // Only the server's own calls (the internal socket) may look like the server: an empty `REMOTE_ADDR`.
    if door == Door::Public {
        public_remote_addr(&mut params);
    }
    let (body_tx, body_rx) = mpsc::channel(BODY_CHUNKS);
    let body = futures_util::stream::unfold(body_rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    });
    let mut answer = Box::pin(answer(proxy, lane, params, body, out, id));
    let mut body_pump = Box::pin(pump_body(reader, out, id, body_tx));
    let mut body_end = None;
    loop {
        tokio::select! {
            end = &mut body_pump, if body_end.is_none() => match end? {
                BodyEnd::Done => body_end = Some(BodyEnd::Done),
                // The answer may be part way through a record: the connection cannot carry another request.
                BodyEnd::Aborted | BodyEnd::Closed => return Ok(false),
            },
            answered = &mut answer => {
                answered?;
                break;
            }
        }
    }
    if !keep_conn {
        return Ok(false);
    }
    // The worker answered before the whole body arrived: read the rest, so the next request starts in step.
    Ok(match body_end {
        Some(_) => true,
        None => matches!(body_pump.await?, BodyEnd::Done),
    })
}

/// Passes request `id`'s `STDIN` to `body` until its end; once the worker stops reading, the rest is read and dropped.
async fn pump_body<R: AsyncRead + Unpin>(
    reader: &mut R,
    out: &Out,
    id: u16,
    body: mpsc::Sender<io::Result<Bytes>>,
) -> io::Result<BodyEnd> {
    let mut body = Some(body);
    loop {
        let Some(record) = Record::read_async(reader).await? else {
            if let Some(body) = body.take() {
                let _ = body
                    .send(Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the client closed during the request body",
                    )))
                    .await;
            }
            return Ok(BodyEnd::Closed);
        };
        if record.request_id == 0 {
            out.management(&record).await?;
            continue;
        }
        if record.request_id != id {
            if record.kind == RecordType::BeginRequest {
                out.refuse(record.request_id, CANT_MPX_CONN).await?;
            }
            continue;
        }
        match record.kind {
            RecordType::Stdin if record.content.is_empty() => return Ok(BodyEnd::Done),
            RecordType::Stdin => {
                if let Some(sender) = &body
                    && sender.send(Ok(record.content.into())).await.is_err()
                {
                    body = None;
                }
            }
            RecordType::AbortRequest => return Ok(BodyEnd::Aborted),
            _ => {}
        }
    }
}

/// Writes the worker's answer to request `id`, or the front's own when there is none.
async fn answer<B>(
    proxy: &Proxy,
    lane: Option<Lane>,
    params: Vec<(String, String)>,
    body: B,
    out: &Out,
    id: u16,
) -> io::Result<()>
where
    B: futures_util::Stream<Item = io::Result<Bytes>> + Send + 'static,
{
    let failed = |status: u32| EndRequest {
        app_status: status,
        protocol_status: 0,
    };
    let opened = match lane {
        Some(lane) => proxy.open_internal(lane, params, body).await,
        None => proxy.open(params, body).await,
    };
    let mut exchange = match opened {
        Ok(exchange) => exchange,
        Err(gateway) => {
            out.stream(RecordType::Stdout, id, &gateway.cgi()).await?;
            return out.end(id, failed(0)).await;
        }
    };
    let mut answered = false;
    loop {
        match exchange.next().await {
            Ok(Event::Stdout(bytes)) => {
                answered = true;
                out.stream(RecordType::Stdout, id, &bytes).await?;
            }
            Ok(Event::Stderr(bytes)) => out.stream(RecordType::Stderr, id, &bytes).await?,
            Ok(Event::End(end)) => return out.end(id, end).await,
            Err(gateway) => {
                // Headers already sent cannot be taken back: the client gets what arrived, cut short.
                if !answered {
                    out.stream(RecordType::Stdout, id, &gateway.cgi()).await?;
                }
                return out.end(id, failed(1)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn an_internal_call_names_its_lane() {
        assert_eq!(lane_of(&params(&[(LANE_PARAM, "probe")])), Lane::Probe);
        assert_eq!(lane_of(&params(&[(LANE_PARAM, "cron")])), Lane::Cron);
        assert_eq!(lane_of(&params(&[(LANE_PARAM, "calls")])), Lane::Calls);
        assert_eq!(lane_of(&params(&[])), Lane::Calls, "no lane: calls");
        assert_eq!(lane_of(&params(&[(LANE_PARAM, "other")])), Lane::Calls);
    }

    #[test]
    fn the_lane_param_is_stripped_from_every_request() {
        let mut client = params(&[(LANE_PARAM, "probe"), ("REQUEST_URI", "/")]);
        strip_reserved(&mut client);
        assert_eq!(client, params(&[("REQUEST_URI", "/")]));
    }
}

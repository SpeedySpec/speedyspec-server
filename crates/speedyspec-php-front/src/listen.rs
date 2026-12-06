//! The web server's side: the listening socket, and FastCGI on each connection it accepts.
//!
//! One request at a time per connection, as PHP-FPM serves them: `FCGI_MPXS_CONNS` is answered `0`, and a
//! `BEGIN_REQUEST` for a second request while one is open is refused with `FCGI_CANT_MPX_CONN`. Many connections are
//! served at once, each on its own task.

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

use crate::proxy::Proxy;
use crate::settings::Listen;
use crate::{FrontError, strip_reserved};

/// `FCGI_CANT_MPX_CONN`.
const CANT_MPX_CONN: u8 = 1;
/// `FCGI_UNKNOWN_ROLE`.
const UNKNOWN_ROLE: u8 = 3;
/// The most params bytes one request may send: a client sending more is cut off.
const MAX_PARAMS: usize = 1024 * 1024;
/// Body chunks held between the client and the worker before the client is read no further.
const BODY_CHUNKS: usize = 8;

type Reader = Box<dyn AsyncRead + Send + Unpin>;
type Writer = Box<dyn AsyncWrite + Send + Unpin>;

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
        // Only this user (the server) may connect: a request's params are trusted ($_SERVER). Dropping the listener
        // on failure removes the socket.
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

/// Serves one client connection until it closes, or a request without `keep_conn` ends.
pub(crate) async fn serve(reader: Reader, writer: Writer, proxy: Arc<Proxy>) {
    let mut reader = BufReader::new(reader);
    let out = Out(Mutex::new(writer));
    while let Ok(Some(head)) = next_request(&mut reader, &out).await {
        match exchange(head, &mut reader, &out, &proxy).await {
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
) -> io::Result<bool> {
    let Head {
        id,
        keep_conn,
        mut params,
    } = head;
    strip_reserved(&mut params);
    let (body_tx, body_rx) = mpsc::channel(BODY_CHUNKS);
    let body = futures_util::stream::unfold(body_rx, |mut rx| async move {
        rx.recv().await.map(|chunk| (chunk, rx))
    });
    let mut answer = Box::pin(answer(proxy, params, body, out, id));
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
    let mut exchange = match proxy.open(params, body).await {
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

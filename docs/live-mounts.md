# Live mounts: WebSocket and WebTransport

Status: accepted, implemented (2026-12-05). [Implementation notes](#implementation-notes) records where the code
differs from the decisions below.

A **live mount** lets a browser keep one connection open to a PHP app and send it many messages: a WebSocket
(HTTP/1.1 `Upgrade`, or HTTP/2 extended CONNECT, RFC 8441) or a WebTransport session (HTTP/3 extended CONNECT). The
first user is the admin API (`ss-admin-api/v1`), whose messages are JSON-RPC 2.0 calls to its routes. The server does
not know that: it moves messages between the client and the app and never reads them.

This is the "live connections" step of the gate design's transport roadmap. It is app-agnostic and done once.

## Decisions

### 1. An app declares that it is live

The release manifest's PHP section gains an optional `live` section:

```json
"php": { "live": { "protocols": ["ss-jsonrpc.v1"] } }
```

`protocols` lists the application protocols the app speaks: non-empty, each an HTTP token, none starting with
`bearer.` (that prefix carries credentials, decision 3). A mount is live when its app's **active** manifest has a
`live` section; there is no per-mount switch. Config gains one setting:

```toml
[live]
max_in_flight = 4   # messages per connection waiting for or using a worker
```

Every manifest struct is `deny_unknown_fields`, so a server older than this change refuses a release that declares
`live`. Such a release sets `requires.server` to the first server release that reads it.

### 2. Recognizing an upgrade

In `Gate::answer`, after the steps every request takes on its mount (path normalization, mount resolution,
`is_internal`, maintenance, the access check for `signed-in` mounts), a request is an upgrade when it is:

- HTTP/1.1 `GET` with `Connection: upgrade` and `Upgrade: websocket`;
- HTTP/2 `CONNECT` with `:protocol websocket` (turned on with `Server::http2_mut().enable_connect_protocol()` on TCP
  listeners; today hyper's default leaves it off);
- HTTP/3 `CONNECT` with `:protocol webtransport` (already on: salvo's quinn builder enables extended CONNECT and
  WebTransport, and such a request reaches `Gate` today as an ordinary request).

On an app **without** `live`: an HTTP/1.1 upgrade is served as the plain `GET` it also is (the `Upgrade` header is
ignored, as today); a CONNECT answers `501`.

So a live upgrade passes the same gate as any request on its mount, including the access check: the admin gate
checks the session at upgrade exactly as it does for any admin path.

### 3. Handshake: the app decides

The server does not accept the upgrade on its own. It sends the app the upgrade as an ordinary `GET` of the same URI,
through the app's normal worker pool:

- the client's end-to-end headers, without hop-by-hop headers, without `Sec-WebSocket-*`, `WT-*` and without any
  client-sent `X-SS-Live*` header;
- `X-SS-Live: websocket` or `X-SS-Live: webtransport`;
- `X-SS-Live-Protocols: <the offered protocols, credentials removed>`;
- `Authorization: Bearer <token>` when the client offered a protocol `bearer.<token>` (a WebSocket subprotocol, or a
  WebTransport protocol in `WT-Available-Protocols`). Browsers cannot set `Authorization` on either kind of
  connection; this is how a page on another origin presents its session token. The `bearer.` protocol is never
  selected, echoed or logged.

Only a `200` answer with `X-SS-Live-Accept: <one of the offered protocols>` upgrades. The upgrade then selects that
protocol (`Sec-WebSocket-Protocol`, or `WT-Protocol`). Any other answer is sent to the client as the refused upgrade's
response (for example the app's `401` or `403` JSON), and no connection is opened.

The handshake and every message are ordinary requests to the upgrade's path, resolved as for a visitor: a PHP script
that the path names runs, any other path reaches the mount's entry script, and a path that resolves to a static file,
or to a directory redirect, has no script to decide, so the upgrade answers `502`.

The app authenticates the handshake as it authenticates any request (for the admin API: WordPress's REST
authentication, the bearer token, or the cookie with its `wp_rest` nonce in the URL), and checks `Origin` itself:
browsers apply no CORS to WebSocket, so the app's origin check is the defence against cross-site WebSocket hijacking.

### 4. Relay: every message is an ordinary request

The **live channel** is the app's existing FastCGI pool. Each message becomes:

```
POST <the upgrade's URI>
<the handshake's headers>
Content-Type: application/json
<the message as the body>
```

taken through `pool.acquire()` like any visitor request and bounded by `request_timeout`.

- WebSocket: each **text** message is one relay request.
- WebTransport: each **bidirectional stream**, read to its end, is one relay request; the answer is written on the
  same stream, which is then finished. Datagrams and unidirectional streams are not used.

The app's answer decides what happens:

| Answer | Server does |
| --- | --- |
| `200` | sends the body back: a WebSocket text message, or written to the stream |
| `204` | sends nothing |
| `401` / `403` | closes the connection with `4401` / `4403` |
| anything else, a timeout, a crashed or poisoned worker | closes with `1011` |

A worker serves one message at a time, and a connection is not pinned to a worker: consecutive messages may go to
different workers, as consecutive REST requests do. At most `max_in_flight` messages per connection are being relayed
or waiting for a worker; the server reads the next message only when one finishes (back-pressure, no queue). Answers
may come back in a different order than the messages; the app's protocol pairs them (JSON-RPC ids for the admin API).

### 5. Limits and liveness

- Messages over 1 MiB (either direction) close the connection with `1009`.
- Binary WebSocket messages close it with `1003`.
- A ping every 30 s; no traffic for 120 s closes it with `1001` (Going Away). Every frame counts as traffic, pongs
  included, so the idle close reaches only peers that stop answering pings.
- Every send (an answer, a ping, a close) gives up after a few seconds: a peer that keeps its connection open but
  stops reading is dropped, so it cannot hold up pings, the idle close or the drain.

### 6. Draining and handoff

When a generation stops accepting (`stop_accepting`), every live connection is closed at once with `1012` (Service
Restart); a WebTransport session is closed with application code `1012`. Relays already running finish first,
bounded by `request_timeout`. An upgrade that arrives while the generation drains is refused before its handshake
with `503` and `Retry-After: 1`. Without this, `wait_idle` would wait out its 30 s for connections that never go idle.
Clients reconnect, and reach the new generation. Connections are never handed between generations.

### 7. Sign-out and revocation

The server does not track which user a live connection belongs to (`AccessDecision::Allowed`'s identity is still
discarded). The app refuses the next message after a sign-out or revocation, which closes the connection (`4401`).
The `changes` poll is unchanged. Pushing revocations to open connections is later work.

### 8. Replicas

A live connection belongs to the replica that accepted it. Nothing about it is shared or coordinated: replicas stay
independent behind a load balancer, with or without `[cluster]`.

### 9. Why not a separate framed socket

The admin API design first proposed a long-lived, length-prefixed stream from the server to a runtime worker. Two
facts rule it out:

- A worker is single-threaded and serves one request at a time. A per-connection stream to a worker would pin that
  worker for the connection's life.
- The gate design rejected a server-only way into the runtime (a reserved FastCGI parameter) and a second control
  socket (its approaches A and B). The handshake and every message here are ordinary requests to an ordinary endpoint,
  authenticated like any other; any HTTP client may send the same `POST` and gets the same answer.

So the runtime keeps one way in, FastCGI, and the server–runtime contract gains only names, not a protocol.

## What the server–runtime contract gains

`speedyspec-runtime-contract` 0.7.0, module `live` (additive, minor): the protocol `ss-jsonrpc.v1`, the `bearer.`
prefix and its parser, the header names `X-SS-Live`, `X-SS-Live-Protocols`, `X-SS-Live-Accept`, the 1 MiB limit, the
default `max_in_flight` (4), the idle and ping times, and the close codes (`1003`, `1009`, `1011`, `1012`, `4401`,
`4403`).

## Ports and adapters

- **Domain** (`speedyspec-server-domain::manifest`): `LiveSection { protocols }` on `PhpSection`, checked in `check`.
- **Presentation** (`speedyspec-server-presentation`): the port `LiveEndpoint` beside `PhpEndpoint`:

  ```rust
  #[async_trait]
  pub trait LiveEndpoint: Send + Sync {
      async fn handshake(&self, call: &PhpCall, request: &LiveRequest, offered: &[String]) -> Handshake;
      async fn frame(&self, call: &PhpCall, request: &LiveRequest, body: Bytes) -> FrameAnswer;
  }
  pub enum Handshake { Accepted { protocol: String, headers: HeaderMap }, Refused(Response) }
  pub enum FrameAnswer { Reply(Bytes), Nothing, Close(u16) }
  ```

  `AppHandle::Php` gains `live: Option<Arc<dyn LiveEndpoint>>`. The connection kinds are a **Strategy** behind one
  `LiveSession` trait (`WsSession` over HTTP/1.1 and HTTP/2 with `tokio-tungstenite`; `WtSession` over the HTTP/3
  connection salvo hands the CONNECT), each driving the same relay loop (**Template Method**: read, limit, relay,
  answer, close). A `WtSession`'s answer stream is an RAII guard (`WtReply`): dropped unanswered, it is reset.
- **Adapter** (`crates/speedyspec-server/src/php/live.rs`): `FastCgiLiveRelay` implements `LiveEndpoint` over the
  pool, building its requests as `PhpRequestHandler` does.

## Sequence

```
client            server (Gate)                 app worker (PHP)
  | upgrade ------> | mount, internal, maintenance, access check
  |                 | GET <uri> + X-SS-Live --------> | authenticate, check Origin
  |                 | <------ 200 X-SS-Live-Accept --- |
  | <--- 101 / 200 -|
  | message ------> | POST <uri> (body = message) --> | handle (one request)
  | <--- message ---| <------------- 200 body ------- |
  | message ------> | POST <uri> -------------------> |
  |                 | <------------- 401 ------------- |  (signed out)
  | <--- close 4401-|
```

## Tests (`crates/speedyspec-server/tests/live.rs`, with an echo fixture app)

WebSocket: echo over HTTP/1.1; echo over HTTP/2 extended CONNECT; the bearer protocol relayed as `Authorization` and
never echoed or logged; a refused handshake relayed to the client; an app without `live` ignores `Upgrade`; client
`X-SS-Live` headers stripped; `401` closes `4401`; a binary message closes `1003`; 1 MiB + 1 closes `1009`; idle close;
drain closes `1012`; `max_in_flight` bounds concurrency without losing answers; the access check runs before any
handshake. WebTransport: echo over HTTP/3; bearer relayed and not echoed; concurrent streams; `4401`; `1009`; `1012`;
a WebTransport CONNECT to an app without `live` answers `501`.

If salvo and hyper cannot hand an RFC 8441 stream to `tokio-tungstenite`, extended CONNECT stays off for HTTP/2
(browsers then open WebSockets over HTTP/1.1) and this note records it.

## Implementation notes

What the code does that the decisions above do not say, or say differently:

- **The relay request is a snapshot.** `LiveEndpoint` takes a `LiveRequest` (kind, URI, version, relay headers, local
  port) copied from the upgrade, not the `salvo::Request`: the connection outlives the upgrade request, and every
  message's `POST` is built from the same snapshot.
- **An accepted handshake relays the app's headers.** `Handshake::Accepted` carries the app answer's end-to-end headers
  (a `Set-Cookie`, say) without hop-by-hop, transport (`Sec-WebSocket-*`, `WT-*`) and `X-SS-Live*` headers; the
  upgrade's answer sends them.
- **Idle close.** A connection silent for 120 s closes with `1001`. Under the `test-hooks` feature,
  `SPEEDYSPEC_TEST_LIVE_IDLE_MS` shortens that wait (the `idle_closes` test uses 2 s).
- **WebTransport accepts its own session.** salvo-http3's `WebTransportSession::accept` answers the CONNECT itself,
  with no app headers and no `WT-Protocol`, and cannot close a session with a code. The server accepts the session
  over the same h3 connection instead (h3's third-party-backend interface, as salvo-http3 does): it answers `200` with
  the app's headers, `WT-Protocol` and `sec-webtransport-http3-draft: draft02`, and closes with the
  `CLOSE_WEBTRANSPORT_SESSION` capsule (draft-ietf-webtrans-http3-02, the version h3 0.0.8 and browsers speak)
  carrying the close code, then waits up to 2 s for the client to finish its side of the CONNECT stream. A CONNECT
  whose client SETTINGS do not enable WebTransport and HTTP/3 datagrams answers `400`.
- **One WebTransport stream is read at a time**, and only while the relay loop has a free slot, so at most
  `max_in_flight` messages are read or relayed per session. A stream reset by the client before its end is dropped
  unanswered. A stream left unanswered when the session closes is reset with `WEBTRANSPORT_SESSION_GONE`.
- **The session owns its QUIC connection.** salvo serves nothing else on a connection while a WebTransport session
  runs on it: an HTTP/3 request sent on that connection is reset with `H3_REQUEST_REJECTED` (the client retries it on
  another connection). Unidirectional streams are dropped as they arrive; datagrams are never read.
- **WebTransport liveness.** WebTransport has no ping; QUIC keeps the connection alive. Any packet from the client
  during a ping period (30 s) counts as traffic, so the idle close reaches only a client the server stopped hearing
  from.
- **Draining waits for WebTransport.** A draining generation releases its QUIC endpoint at once for the next one,
  which ends every QUIC connection. So `stop_accepting` first closes the live connections and waits up to 5 s
  (`QUIC_LIVE_GRACE`) for the WebTransport sessions to answer their relays in flight and send `1012`; a relay still
  running after that is cut by the QUIC close (`UPGRADE_CLOSE_CODE`). Meanwhile new QUIC connections are still served,
  and a new session is refused with `503`.
- **The WebTransport test client.** h3's client has no WebTransport side, so `tests/support/h3.rs` gives its control
  stream a browser's SETTINGS and opens the session's streams on the QUIC connection with the WebTransport stream
  header; no WebTransport crate is added.

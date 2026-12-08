//! The live transports end to end over WebSocket: HTTP/1.1 `Upgrade` and HTTP/2 extended CONNECT, through the real
//! `speedyspec-server` to a real `admin-api` worker. The cases are in `support/cases.rs`.

#[macro_use]
mod support;

every_case!(http1 => Http1, http2 => Http2);

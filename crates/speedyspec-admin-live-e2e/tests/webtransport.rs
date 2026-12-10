//! The live transports end to end over WebTransport (HTTP/3 extended CONNECT), through the real `speedyspec-server`
//! to a real `admin-api` worker. The cases are in `support/cases.rs`.

#[macro_use]
mod support;

every_case!(webtransport => Http3);

//! End-to-end tests of the admin API's live transports. Everything is in `tests/`: a real `speedyspec-server` serving
//! an `admin-api` PHP app (the parity stand-in) whose release declares `php.live`, reached over WebSocket on HTTP/1.1
//! and HTTP/2, over WebTransport on HTTP/3, and over REST for comparison.

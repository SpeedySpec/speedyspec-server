//! The admin API's live transports, in the runtime: JSON-RPC 2.0 frames turned into calls of admin routes.
//!
//! The server relays each live client message (WebSocket or WebTransport) as an ordinary `POST /live` to the admin
//! route [`LIVE_FRAME_ROUTE`]; this crate answers it. A call's `method` is an admin route name
//! (`ss-admin-api/settings-update`), its `params` hold the path parameters, query and body, and each result or error
//! is the route's own REST answer.
//!
//! Patterns: Front Controller (`/live` is the one entry for every call in a frame, the `routes` module); Template Method
//! ([`FrameRun::run`] fixes the order: decode, limit, guard, resolve, dispatch, map, encode, and the ports vary the
//! steps); Adapter ([`reply_for`] maps a route's REST answer onto a JSON-RPC reply); Value Objects (the frame, call
//! and reply values live in `speedyspec-live-contracts`); Ports and Adapters ([`LiveDispatch`], [`LiveGuard`] and
//! [`LiveHandshake`] are implemented at the edges).
//!
//! [`LiveDispatch`]: speedyspec_live_contracts::LiveDispatch
//! [`LiveGuard`]: speedyspec_live_contracts::LiveGuard

mod codec;
mod frame;
mod resolve;
mod rest_map;
mod routes;

pub use codec::{decode_frame, encode_replies};
pub use frame::{FrameRun, credential};
pub use resolve::CallResolver;
pub use rest_map::reply_for;
pub use routes::{LIVE_FRAME_ROUTE, LIVE_ROUTE, LiveHandshake, live_registrar};

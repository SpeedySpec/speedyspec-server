//! Salvo wiring: the only crate besides the binary that knows the HTTP framework.

pub mod forwarded;
pub mod handlers;
pub mod live;
pub mod live_session;
pub mod live_webtransport;
pub mod path;
pub mod service;

pub use forwarded::{ForwardedHeaders, RequestOrigin, origin};
pub use handlers::{
    AppHandle, Fallback, FrameAnswer, Handshake, LiveEndpoint, LiveKind, LiveRequest, PhpCall,
    PhpEndpoint, StaticApp,
};
pub use live::LiveApps;
pub use live_session::{LiveDrain, LiveSettings};
pub use path::{PathRejection, normalize};
pub use service::{ServeState, build_router};

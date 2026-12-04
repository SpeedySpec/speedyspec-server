//! The two admin routes at `/live`: the handshake (`GET`) and one frame (`POST`). A Front Controller: every call of
//! every transport enters through them.

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName,
};
use speedyspec_rest_contracts::RestMethod;

use crate::frame::FrameRun;

/// The handshake route's name: `GET /live`.
pub const LIVE_ROUTE: &str = "ss-admin-api/live";
/// The frame route's name: `POST /live`, one JSON-RPC frame.
pub const LIVE_FRAME_ROUTE: &str = "ss-admin-api/live-frame";

/// Answers the handshake the server makes before it upgrades a connection: authenticates the request and checks its
/// origin. The runtime implements it.
pub trait LiveHandshake {
    /// The handshake's answer for `call`; a refusal is an error status.
    fn answer(&self, call: &AdminCall) -> AdminReply;
}

struct HandshakeRoute(Rc<dyn LiveHandshake>);

impl PlainRouteHandler for HandshakeRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(self.0.answer(call))
    }
}

struct FrameRoute(Rc<dyn Fn() -> FrameRun>);

impl PlainRouteHandler for FrameRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok((self.0)().run(call))
    }
}

fn route(name: &str, method: RestMethod, handler: Rc<dyn PlainRouteHandler>) -> AdminRoute {
    AdminRoute {
        name: RouteName::new(name).expect("the live route names are valid"),
        route: "/live".to_owned(),
        methods: vec![method],
        handler: RouteHandler::Plain(handler),
        // The handshake and each frame authenticate as any REST request does; the routes themselves serve everyone.
        capability: None,
        hooks: Vec::new(),
    }
}

/// Registers the live routes. `run` builds the [`FrameRun`] for a request, since a worker resolves its ports per
/// request.
pub fn live_registrar(
    run: Rc<dyn Fn() -> FrameRun>,
    handshake: Rc<dyn LiveHandshake>,
) -> Registrar {
    Rc::new(move |_pages, routes| {
        let all = [
            route(
                LIVE_ROUTE,
                RestMethod::Get,
                Rc::new(HandshakeRoute(handshake.clone())),
            ),
            route(
                LIVE_FRAME_ROUTE,
                RestMethod::Post,
                Rc::new(FrameRoute(run.clone())),
            ),
        ];
        for r in all {
            routes
                .register(r)
                .expect("the live routes' patterns compile");
        }
    })
}

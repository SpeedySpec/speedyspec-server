//! `comments/{id}`: one route, one operation (`ss-admin-api/comments-item`), serving the controller's two endpoints of
//! the path. The handler dispatches on the call's method: `DELETE` is `delete_item()` ([`crate::delete`]); `POST`,
//! `PUT` and `PATCH` (`WP_REST_Server::EDITABLE`) are `update_item()`.

use speedyspec_admin_content::ContentPortsFactory;
use speedyspec_admin_content::errors::internal;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_rest_contracts::RestMethod;

use crate::args::CommentRoute;
use crate::delete::delete_item;
use crate::operations::pending;

/// The `comments/{id}` handler.
pub(crate) struct ItemRoute {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for ItemRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        match call.method {
            RestMethod::Delete => delete_item(&p, call),
            // `update_item()` lands with its task; until then, its checks and 501.
            RestMethod::Post | RestMethod::Put | RestMethod::Patch => {
                pending(&p, call, CommentRoute::Edit)
            }
            // The router dispatches only the methods the route registers.
            _ => Err(internal(&p)),
        }
    }
}

//! The term routes' handlers. Each checks its arguments, then its permission; a route whose task has not landed
//! then answers 501 area `terms`, having called no term port.

use speedyspec_admin_content::ContentPortsFactory;
use speedyspec_admin_content::errors::unavailable;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};

use crate::args::{TermRoute, parse_args, parse_search_args};
use crate::permissions::{
    check_bulk, check_create, check_delete, check_inline, check_search, check_update,
};

/// A route of the controllers, checked as they check it, before its work lands.
pub(crate) struct Pending {
    pub(crate) ports: ContentPortsFactory,
    /// `None` for `terms/search`.
    pub(crate) route: Option<TermRoute>,
}

impl PlainRouteHandler for Pending {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let Some(route) = self.route else {
            if let Err(reply) = parse_search_args(&p, call) {
                return Ok(reply);
            }
            check_search(&p, user)?;
            return Err(unavailable("terms"));
        };
        let args = match parse_args(&p, call, route) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let id = args.id.unwrap_or(0);
        match route {
            TermRoute::Create => check_create(&p, user, &args.taxonomy),
            TermRoute::Inline => check_inline(&p, user, &args.taxonomy, id),
            TermRoute::Update => check_update(&p, user, &args.taxonomy, id),
            TermRoute::Delete => check_delete(&p, user, &args.taxonomy, id, &args.screen),
            TermRoute::Bulk => check_bulk(&p, user, &args.taxonomy),
        }?;
        Err(unavailable("terms"))
    }
}

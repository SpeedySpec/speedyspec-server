#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`links_registrar`] registers the plain routes: `links` (POST), `links/{id}` (POST and DELETE, one route
//!   answering each method) and `links/categories` (POST). [`links_operations`] gives the operations' contracts and
//!   handlers for the runtime to bind (`links/bulk`, which lands with its own task).
//! - [`permissions`] is the controller's `permissions_check()` ([`permissions::check_links`]).
//! - [`fields`] is `wp_admin_link_fields()` ([`fields::LINK_FIELDS`]) and the controller's `fields()`.
//! - [`write`] is the controller's `write()` bracket (`WriteScope::run( "link", .. )`).
//! - [`save`] is `links` POST and `links/{id}` POST: `create_item()` and `update_item()` over
//!   `wp_admin_save_link()` ([`save::save_link`], [`save::prepare_link`]).
//! - [`delete`] is `links/{id}` DELETE: `delete_item()` over `wp_admin_delete_link()` ([`delete::delete_link`]).
//! - [`categories`] is `links/categories` POST: `add_categories()` over `wp_admin_add_link_categories()`
//!   ([`categories::add_link_categories`]).
//!
//! Patterns: Ports and Adapters (every dependency is a port in `ContentPorts`); Service Locator, optional (the ports
//! are resolved per request by the factory the registrar is given); Transaction Script (one per reference admin
//! function); Template Method (the write bracket, [`write::write`]).

pub mod categories;
pub mod delete;
pub mod fields;
pub mod permissions;
pub mod save;
pub mod write;

use std::rc::Rc;

use speedyspec_admin::redirect_target;
use speedyspec_admin_content::{
    ArgSpec, ArgType, Args, ContentOperation, ContentPorts, ContentPortsFactory, TextRedirects,
    route_name,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

use categories::AddCategories;
use delete::DeleteLink;
use save::{CreateLink, UpdateLink};

/// `POST links`: the Add Link form (a plain route).
pub const LINKS_CREATE: &str = "ss-admin-api/links-create";
/// `POST links/{id}` (the Edit Link form) and `DELETE links/{id}` (a plain route answering both methods).
pub const LINKS_ITEM: &str = "ss-admin-api/links-item";
/// `POST links/categories`: the Categories box's Add New Category (a plain route).
pub const LINKS_CATEGORIES: &str = "ss-admin-api/links-categories";
/// `POST links/bulk`: the Links list's bulk actions (an operation).
pub const LINKS_BULK: &str = "ss-admin-api/links-bulk";

/// A link's route parameter.
const ID: &str = "(?P<id>[\\d]+)";

/// The link routes, registered at the start of every request. They are plain: none builds its answer through a
/// filter. `links/{id}` is one route whose handler answers `POST` and `DELETE` ([`Item`]), so it keeps one name.
pub fn links_registrar(ports: ContentPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        let plain = |name: &str,
                     route: String,
                     methods: Vec<RestMethod>,
                     handler: Rc<dyn PlainRouteHandler>| AdminRoute {
            name: route_name(name),
            route,
            methods,
            handler: RouteHandler::Plain(handler),
            capability: None,
            hooks: Vec::new(),
        };
        for route in [
            plain(
                LINKS_CREATE,
                "/links".to_owned(),
                vec![RestMethod::Post],
                Rc::new(CreateLink {
                    ports: ports.clone(),
                }),
            ),
            plain(
                LINKS_CATEGORIES,
                "/links/categories".to_owned(),
                vec![RestMethod::Post],
                Rc::new(AddCategories {
                    ports: ports.clone(),
                }),
            ),
            plain(
                LINKS_ITEM,
                format!("/links/{ID}"),
                vec![RestMethod::Post, RestMethod::Delete],
                Rc::new(Item {
                    update: UpdateLink {
                        ports: ports.clone(),
                    },
                    delete: DeleteLink {
                        ports: ports.clone(),
                    },
                }),
            ),
        ] {
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

/// The link routes that are operations: their contracts and handlers. None yet: `links/bulk` lands with its own
/// task.
pub fn links_operations(_ports: ContentPortsFactory) -> Vec<ContentOperation> {
    Vec::new()
}

/// `links/{id}`: `POST` saves ([`UpdateLink`]), `DELETE` deletes ([`DeleteLink`]).
struct Item {
    update: UpdateLink,
    delete: DeleteLink,
}

impl PlainRouteHandler for Item {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        match call.method {
            RestMethod::Delete => self.delete.handle(call),
            // The route is registered for `POST` and `DELETE` only.
            _ => self.update.handle(call),
        }
    }
}

/// The `id` path parameter: an integer.
pub(crate) fn id_spec() -> ArgSpec {
    ArgSpec::new("id", ArgType::Integer)
}

/// `(int) $request['id']`.
pub(crate) fn path_id(args: &Args) -> u64 {
    args.int("id")
        .and_then(|id| u64::try_from(id).ok())
        .unwrap_or(0)
}

/// The controller's `list_target()`: the Links list, where the save and the delete redirect.
pub(crate) fn list_target(p: &ContentPorts) -> Value {
    let h = p.helpers.as_ref();
    let list = h.admin_url("link-manager.php");
    redirect_target(&list, &list, &TextRedirects(h)).to_value()
}

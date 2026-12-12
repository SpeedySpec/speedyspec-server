#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`media_registrar`] registers every route of the area; [`media_operations`] gives them as operations for the
//!   runtime to bind (each fires hooks of its own).
//! - [`permissions`] holds the controllers' permission checks.
//! - `bulk` is `media/bulk` (`wp_admin_bulk_media()` and the controller's `run()`, which `media/attach` shares);
//!   `attach` is `media/attach` (`wp_admin_media_attach()`, `_wp_admin_media_attach_redirect()`); `upload` is
//!   `media/upload` (`upload_item()`, `upload_failed()`, `_wp_admin_upload_post_id()`) and `item` its answer
//!   (`wp_admin_media_item()`).
//!
//! Patterns: Ports and Adapters (every dependency is a port in `ContentPorts`); Service Locator, optional (the ports
//! are resolved per request by the factory the registrar is given); Transaction Script (one function per reference
//! admin function: `bulk_media`, `media_attach`, `media_attach_redirect`, `run`, `upload_post_id`, `media_item`).

mod attach;
mod bulk;
mod item;
mod operations;
pub mod permissions;
mod upload;

use std::rc::Rc;

use speedyspec_admin_content::{ContentPortsFactory, route_name};
use speedyspec_admin_contracts::{AdminRoute, Registrar, RouteHandler};
use speedyspec_rest_contracts::RestMethod;

pub use operations::media_operations;
pub use upload::UPLOAD_ID_HEADER;

/// `POST media/bulk`: the Media Library's bulk actions (an operation).
pub const MEDIA_BULK: &str = "ss-admin-api/media-bulk";
/// `POST media/attach`: Attach and Detach (an operation).
pub const MEDIA_ATTACH: &str = "ss-admin-api/media-attach";
/// `POST media/upload`: the async upload (an operation).
pub const MEDIA_UPLOAD: &str = "ss-admin-api/media-upload";

/// The media routes, registered at the start of every request.
pub fn media_registrar(_ports: ContentPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        let operation = |name: &str, route: &str, hooks: &[&str]| AdminRoute {
            name: route_name(name),
            route: route.to_owned(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
        };
        const BULK_HOOKS: &[&str] = &[
            "current_screen",
            "handle_bulk_actions-upload",
            "wp_media_attach_action",
        ];
        for route in [
            operation(MEDIA_BULK, "/media/bulk", BULK_HOOKS),
            operation(MEDIA_ATTACH, "/media/attach", BULK_HOOKS),
            operation(MEDIA_UPLOAD, "/media/upload", &[]),
        ] {
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

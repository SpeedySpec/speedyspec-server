#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`posts_registrar`] registers every route of the area; [`posts_operations`] gives the two that fire hooks of
//!   their own (`posts/{id}/inline`, `posts/bulk`) as operations for the runtime to bind.
//! - [`permissions`] holds the controllers' permission checks (`check_list`, `check_inline`, `check_action`) and
//!   [`PostAction`].
//! - `posts/{id}/inline` (Quick Edit) is `inline_save_post` with `inline_save_data`, the kept fields
//!   (`inline_kept_fields`) and the core answer (`posts_list_answer`).
//! - `posts/bulk` is `bulk_posts` (with `posts_to_empty` for Empty Trash) in the list's classic screen.
//! - `posts/locks` is `check_locked_posts` (`wp_check_locked_posts()` as the route uses it); `posts/find` is
//!   `find_posts` (`wp_admin_find_posts()`).
//! - `posts/{id}/(trash|untrash|delete)` is `run_post_handler`, its redirect `post_handler_redirect` from the
//!   controller's `referer`.
//!
//! Patterns: Ports and Adapters (every dependency is a port in `ContentPorts`); Service Locator, optional (the ports
//! are resolved per request by the factory the registrar is given); Transaction Script (one function per reference
//! admin function: `inline_save_post`, `inline_save_data`, `bulk_posts`, `posts_to_empty`, `run_post_handler`,
//! `post_handler_redirect`, `inline_kept_fields`, `posts_list_answer`, `check_locked_posts`, `find_posts`); Template Method (the write brackets,
//! `WriteScope::without_posted_body`, `DieCapture::run` and `BulkActions::in_screen`); Strategy (the answer builder
//! per screen; the bulk action table, core actions else the plugins' filter; the row delete per post type).

mod action;
mod bulk;
mod find;
mod inline;
mod kept_fields;
mod list_answer;
mod locks;
mod operations;
pub mod permissions;
mod post_types;

use std::rc::Rc;

use speedyspec_admin_content::{ContentPortsFactory, route_name};
use speedyspec_admin_contracts::{AdminRoute, PlainRouteHandler, Registrar, RouteHandler};
use speedyspec_rest_contracts::RestMethod;

use action::Action;
use find::Find;
use locks::Locks;

pub use operations::posts_operations;
pub use permissions::PostAction;

/// `POST posts/{id}/inline`: Quick Edit (an operation).
pub const POSTS_INLINE: &str = "ss-admin-api/posts-inline";
/// `POST posts/bulk`: the Posts list's bulk actions (an operation).
pub const POSTS_BULK: &str = "ss-admin-api/posts-bulk";
/// `POST posts/{id}/{trash|untrash|delete}`: the row actions (a plain route).
pub const POSTS_ACTION: &str = "ss-admin-api/posts-action";
/// `GET posts/locks`: the lock indicator (a plain route).
pub const POSTS_LOCKS: &str = "ss-admin-api/posts-locks";
/// `GET posts/find`: Find Posts (a plain route).
pub const POSTS_FIND: &str = "ss-admin-api/posts-find";

/// The posts routes, registered at the start of every request.
pub fn posts_registrar(ports: ContentPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        let plain = |name: &str,
                     route: &str,
                     method: RestMethod,
                     handler: Rc<dyn PlainRouteHandler>| AdminRoute {
            name: route_name(name),
            route: route.to_owned(),
            methods: vec![method],
            handler: RouteHandler::Plain(handler),
            capability: None,
            hooks: Vec::new(),
        };
        let operation = |name: &str, route: &str, hooks: &[&str]| AdminRoute {
            name: route_name(name),
            route: route.to_owned(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
        };
        for route in [
            operation(
                POSTS_INLINE,
                "/posts/(?P<id>[\\d]+)/inline",
                &[
                    "wp_admin_post_answer_builders",
                    "is_sticky",
                    "editable_slug",
                    "quick_edit_show_taxonomy",
                    "wp_die_handler",
                ],
            ),
            operation(
                POSTS_BULK,
                "/posts/bulk",
                &[
                    "current_screen",
                    "wp_untrash_post_status",
                    "handle_bulk_actions-edit-{post_type}",
                ],
            ),
            plain(
                POSTS_ACTION,
                "/posts/(?P<id>[\\d]+)/(?P<action>trash|untrash|delete)",
                RestMethod::Post,
                Rc::new(Action {
                    ports: ports.clone(),
                }),
            ),
            plain(
                POSTS_LOCKS,
                "/posts/locks",
                RestMethod::Get,
                Rc::new(Locks {
                    ports: ports.clone(),
                }),
            ),
            plain(
                POSTS_FIND,
                "/posts/find",
                RestMethod::Get,
                Rc::new(Find {
                    ports: ports.clone(),
                }),
            ),
        ] {
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

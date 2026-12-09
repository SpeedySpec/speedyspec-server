//! The comment routes as `WP_REST_Admin_Comments_Controller::register_routes()` registers them: five routes, each one
//! operation (`comments/{id}` serves DELETE, POST, PUT and PATCH and dispatches on the call's method), and their
//! handlers. Each handler checks its arguments, then its permission, as the REST server and the controller do; a
//! route whose task has not landed then answers 501 area `comments`.

use std::rc::Rc;

use speedyspec_admin_content::errors::{internal, unavailable};
use speedyspec_admin_content::{ContentOperation, ContentPortsFactory, operation, route_name};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
};
use speedyspec_operation_contracts::Kind;
use speedyspec_rest_contracts::RestMethod;

use crate::args::{CommentRoute, parse};
use crate::permissions::{check_edit, check_list, check_moderation, get_comment};
use crate::{COMMENTS_BULK, COMMENTS_ITEM, COMMENTS_LIST, COMMENTS_REPLY, COMMENTS_STATUS};

/// A comment's route parameter.
const ID: &str = "(?P<id>[\\d]+)";

/// The hooks a comment write's answer fires: the `wp_admin_comment_answer_builders` filter, then what the core
/// builders fire (the Dashboard's screen and row, its views, the Comments list's query and table), in that order.
const ANSWER_HOOKS: &[&str] = &[
    "wp_admin_comment_answer_builders",
    "current_screen",
    "comment_author_link_rel",
    "get_avatar_comment_types",
    "get_comment_author_link",
    "comment_excerpt",
    "comment_status_links",
    "views_dashboard",
    "comment_row_actions",
    "get_avatar",
    "comments_list_table_query_args",
];

/// [`ANSWER_HOOKS`], then `comment_edit_redirect`, which the `comment` builder fires after a save.
const EDIT_HOOKS: &[&str] = &[
    "wp_admin_comment_answer_builders",
    "current_screen",
    "comment_author_link_rel",
    "get_avatar_comment_types",
    "get_comment_author_link",
    "comment_excerpt",
    "comment_status_links",
    "views_dashboard",
    "comment_row_actions",
    "get_avatar",
    "comments_list_table_query_args",
    "comment_edit_redirect",
];

/// One route: its name (the operation's), its pattern, its methods, its kind, its path parameters, the hooks it
/// fires.
struct Route {
    name: &'static str,
    pattern: String,
    methods: Vec<RestMethod>,
    kind: Kind,
    path_params: &'static [&'static str],
    hooks: &'static [&'static str],
    title: &'static str,
    description: &'static str,
}

fn routes() -> [Route; 5] {
    [
        Route {
            name: COMMENTS_LIST,
            pattern: "/comments".to_owned(),
            methods: vec![RestMethod::Get],
            kind: Kind::Query,
            path_params: &[],
            hooks: &["current_screen", "comments_list_table_query_args"],
            title: "List comments",
            description: "Answers the Comments screen's list: its rows and the parts around them.",
        },
        Route {
            name: COMMENTS_BULK,
            pattern: "/comments/bulk".to_owned(),
            methods: vec![RestMethod::Post],
            kind: Kind::Command,
            path_params: &[],
            hooks: &["current_screen", "handle_bulk_actions-edit-comments"],
            title: "Comments bulk action",
            description: "Runs a bulk action of the Comments list (or Empty Spam or Trash) and answers where to go.",
        },
        Route {
            name: COMMENTS_ITEM,
            pattern: format!("/comments/{ID}"),
            methods: vec![
                RestMethod::Delete,
                RestMethod::Post,
                RestMethod::Put,
                RestMethod::Patch,
            ],
            kind: Kind::Command,
            path_params: &["id"],
            hooks: EDIT_HOOKS,
            title: "Delete or edit a comment",
            description: "Deletes a comment (DELETE) or saves Quick Edit's or the Edit Comment page's fields (POST, \
                          PUT, PATCH), and answers for the request's screen.",
        },
        Route {
            name: COMMENTS_STATUS,
            pattern: format!("/comments/{ID}/status"),
            methods: vec![RestMethod::Post],
            kind: Kind::Command,
            path_params: &["id"],
            hooks: ANSWER_HOOKS,
            title: "Moderate a comment",
            description: "Approves, unapproves, spams, unspams, trashes or restores a comment and answers for the \
                          request's screen.",
        },
        Route {
            name: COMMENTS_REPLY,
            pattern: format!("/comments/{ID}/reply"),
            methods: vec![RestMethod::Post],
            kind: Kind::Command,
            path_params: &["id"],
            hooks: ANSWER_HOOKS,
            title: "Reply to a comment",
            description: "Replies to a comment, approving it first when it awaits moderation, and answers for the \
                          request's screen.",
        },
    ]
}

/// The comment routes, registered at the start of every request.
pub fn comments_registrar(_ports: ContentPortsFactory) -> Registrar {
    Rc::new(move |_pages, registry| {
        for route in routes() {
            let route = AdminRoute {
                name: route_name(route.name),
                route: route.pattern,
                methods: route.methods,
                handler: RouteHandler::Operation(route.name.into()),
                capability: None,
                hooks: route.hooks.iter().map(|h| (*h).to_owned()).collect(),
            };
            // The area's own patterns always compile.
            let _ = registry.register(route);
        }
    })
}

/// The comment routes as operations: their contracts, with their path parameters declared, and their handlers.
pub fn comments_operations(ports: ContentPortsFactory) -> Vec<ContentOperation> {
    routes()
        .into_iter()
        .map(|route| {
            operation(
                route.name,
                route.kind,
                route.title,
                route.description,
                route.path_params,
                handler(route.name, &ports),
            )
        })
        .collect()
}

/// The handler of the route `name`.
fn handler(name: &str, ports: &ContentPortsFactory) -> Rc<dyn PlainRouteHandler> {
    Rc::new(Pending {
        ports: ports.clone(),
        route: name.to_owned(),
    })
}

/// A route of the controller, checked as it checks it, before its work lands.
struct Pending {
    ports: ContentPortsFactory,
    route: String,
}

/// The controller's callback for `name` called with `method`, `None` for a method the route does not serve.
fn callback(name: &str, method: RestMethod) -> Option<CommentRoute> {
    Some(match name {
        COMMENTS_LIST => CommentRoute::List,
        COMMENTS_BULK => CommentRoute::Bulk,
        COMMENTS_STATUS => CommentRoute::Status,
        COMMENTS_REPLY => CommentRoute::Reply,
        COMMENTS_ITEM => match method {
            RestMethod::Delete => CommentRoute::Delete,
            RestMethod::Post | RestMethod::Put | RestMethod::Patch => CommentRoute::Edit,
            _ => return None,
        },
        _ => return None,
    })
}

impl PlainRouteHandler for Pending {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        // The router dispatches only the methods the route registers.
        let Some(route) = callback(&self.route, call.method) else {
            return Err(internal(&p));
        };
        let args = match parse(&p, call, route) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        match route {
            CommentRoute::List | CommentRoute::Bulk => check_list(&p, call)?,
            CommentRoute::Delete => {
                check_moderation(&p, call, "delete")?;
            }
            CommentRoute::Edit => {
                check_edit(&p, call)?;
            }
            CommentRoute::Status => {
                let status = args.str("status").unwrap_or_default();
                check_moderation(&p, call, status)?;
            }
            CommentRoute::Reply => {
                // `create_reply_permissions_check()`'s `wp_admin_can_reply_to_comment()` lands with its route.
                get_comment(&p, call)?;
            }
        }
        Err(unavailable("comments"))
    }
}

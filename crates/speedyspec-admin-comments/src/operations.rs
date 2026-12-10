//! The comment routes as `WP_REST_Admin_Comments_Controller::register_routes()` registers them: five routes, each one
//! operation (`comments/{id}` serves DELETE, POST, PUT and PATCH and dispatches on the call's method), and their
//! handlers. Each handler checks its arguments, then its permission, as the REST server and the controller do.

use std::rc::Rc;

use speedyspec_admin_content::errors::internal;
use speedyspec_admin_content::{ContentOperation, ContentPortsFactory, operation, route_name};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
};
use speedyspec_operation_contracts::Kind;
use speedyspec_rest_contracts::RestMethod;

use crate::bulk::BulkComments;
use crate::item::ItemRoute;
use crate::list::ListComments;
use crate::reply::CreateReply;
use crate::status::UpdateStatus;
use crate::{COMMENTS_BULK, COMMENTS_ITEM, COMMENTS_LIST, COMMENTS_REPLY, COMMENTS_STATUS};

/// A comment's route parameter.
const ID: &str = "(?P<id>[\\d]+)";

/// `wp_admin_comment_answer()`'s filter, which every comment write's answer applies first.
const ANSWER_BUILDERS: &[&str] = &["wp_admin_comment_answer_builders"];

/// What the `dashboard` builder (`wp_admin_comment_moderation_answer()`, the default) fires, in order: the screen,
/// the row (`_draft_or_post_title()`, the hooked row actions, the author's `rel`, the avatar, the hooked author link,
/// the excerpt), the author's link, then the views (`wp_count_comments()`, then the hooked views' filters).
const DASHBOARD_ANSWER: &[&str] = &[
    "current_screen",
    "the_title",
    "comment_row_actions",
    "comment_author_link_rel",
    "get_avatar_comment_types",
    "get_avatar",
    "get_comment_author_link",
    "comment_excerpt",
    "wp_count_comments",
    "comment_status_links",
    "views_dashboard",
];

/// What the `edit-comments` builder (`wp_admin_comments_list_answer()`) fires, in order: the base answer's counts, the
/// table's screen and query, the row (row actions, avatar, email, Quick Edit's content, the In response to's title),
/// the views, the author's link.
const LIST_ANSWER: &[&str] = &[
    "wp_count_comments",
    "current_screen",
    "comments_list_table_query_args",
    "comment_row_actions",
    "get_avatar_comment_types",
    "get_avatar",
    "comment_email",
    "comment_edit_pre",
    "the_title",
    "comment_status_links",
    "views_edit-comments",
    "comment_author_link_rel",
    "get_comment_author_link",
];

/// What the `comment` builder (`_wp_admin_comment_edit_answer()`) fires after a save (`edit`) only.
const EDIT_ANSWER: &[&str] = &["comment_edit_redirect"];

/// `GET comments` (`wp_admin_get_comments_list()`), each where it first fires: the screen, `prepare_items()`'s query,
/// the columns read once after it (`_wp_admin_list_table_prime_columns()`); each row (`wp_admin_comments_list_row()`:
/// the row actions, then the author's avatar, name and email, the text, Quick Edit's content, the In response to's
/// title, the plugin columns' cells); `_wp_admin_comments_list_parts()` (the views and their counts, the title, the
/// menu counts); the messages and the heading (no hook of their own first fires there); the filters
/// (`_wp_admin_comments_list_filters()`: the type dropdown, `restrict_manage_comments`, the navigation); then the
/// reply form's editor settings (`wp_admin_quicktags_settings()`). All of them fire in the entered screen.
const LIST_HOOKS: &[&str] = &[
    "current_screen",
    "comments_list_table_query_args",
    "manage_edit-comments_columns",
    "manage_edit-comments_sortable_columns",
    "comment_row_actions",
    "get_avatar_comment_types",
    "get_avatar",
    "comment_author",
    "comment_email",
    "comment_text",
    "comment_edit_pre",
    "the_title",
    "manage_comments_custom_column",
    "wp_count_comments",
    "comment_status_links",
    "views_edit-comments",
    "admin_comment_types_dropdown",
    "restrict_manage_comments",
    "manage_comments_nav",
    "wp_editor_settings",
    "quicktags_settings",
];

/// `POST comments/bulk`: the screen entered, then the plugin handlers of an action that is not core.
const BULK_HOOKS: &[&str] = &["current_screen", "handle_bulk_actions-edit-comments"];

/// The hooks of `blocks`, each once, where it first fires: one request runs one builder, so a write's list is the
/// answer filter, the default builder's hooks in their order, then what each other builder adds, in its order.
fn hooks(blocks: &[&[&'static str]]) -> Vec<&'static str> {
    let mut hooks: Vec<&'static str> = Vec::new();
    for hook in blocks.iter().flat_map(|block| block.iter()) {
        if !hooks.contains(hook) {
            hooks.push(hook);
        }
    }
    hooks
}

/// A moderation, deletion or reply: the answer of the request's screen (the `comment-moderate` builder fires none of
/// its own).
fn answer_hooks() -> Vec<&'static str> {
    hooks(&[ANSWER_BUILDERS, DASHBOARD_ANSWER, LIST_ANSWER])
}

/// One route: its name (the operation's), its pattern, its methods, its kind, its path parameters, the hooks it
/// fires.
struct Route {
    name: &'static str,
    pattern: String,
    methods: Vec<RestMethod>,
    kind: Kind,
    path_params: &'static [&'static str],
    hooks: Vec<&'static str>,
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
            hooks: LIST_HOOKS.to_vec(),
            title: "List comments",
            description: "Answers the Comments screen's list: its rows and the parts around them.",
        },
        Route {
            name: COMMENTS_BULK,
            pattern: "/comments/bulk".to_owned(),
            methods: vec![RestMethod::Post],
            kind: Kind::Command,
            path_params: &[],
            hooks: BULK_HOOKS.to_vec(),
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
            hooks: hooks(&[ANSWER_BUILDERS, DASHBOARD_ANSWER, LIST_ANSWER, EDIT_ANSWER]),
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
            hooks: answer_hooks(),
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
            hooks: answer_hooks(),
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
    let ports = ports.clone();
    match name {
        COMMENTS_LIST => Rc::new(ListComments { ports }),
        COMMENTS_STATUS => Rc::new(UpdateStatus { ports }),
        COMMENTS_ITEM => Rc::new(ItemRoute { ports }),
        COMMENTS_REPLY => Rc::new(CreateReply { ports }),
        COMMENTS_BULK => Rc::new(BulkComments { ports }),
        // `routes()` names only the five above.
        _ => Rc::new(Unrouted { ports }),
    }
}

/// A route `routes()` does not name: unreachable, it answers a failure WordPress would not show.
struct Unrouted {
    ports: ContentPortsFactory,
}

impl PlainRouteHandler for Unrouted {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Err(internal(&(self.ports)()))
    }
}

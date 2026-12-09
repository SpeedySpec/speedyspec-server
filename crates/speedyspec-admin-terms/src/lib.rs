#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`terms_registrar`] registers the six route-method pairs, each an operation; [`terms_operations`] gives their
//!   contracts and handlers for the runtime to bind.
//! - [`args`] holds the routes' arguments ([`args::parse_args`], [`args::TermRoute`], [`args::TermArgs`]) and the
//!   controller's `fields()` ([`args::fields`], [`args::slashed`]).
//! - [`taxonomy`] reads what the routes need of a `WP_Taxonomy` ([`taxonomy::TaxonomyFacts`]).
//! - [`permissions`] holds the controller's checks (`check_taxonomy`, `check`, `check_manage_terms`) and each
//!   route's.
//! - [`errors`] gives the routes' errors (`term_forbidden`, a refusal, a write's failure, a hook's failure).
//! - [`write`] is the controller's `write()` bracket (`WriteScope::run( "term", .. )`).
//! - [`create`] is `terms` POST: `create_item()` over `wp_admin_insert_term()` ([`create::insert_term`]).
//! - [`inline`] is `terms/{id}/inline` POST: `inline_item()` over `wp_admin_inline_save_term()`
//!   ([`inline::inline_save_term`]).
//! - [`update`] is `terms/{id}` POST: `update_item()` over `wp_admin_update_term()` ([`update::update_term`]).
//! - [`delete`] is `terms/{id}` DELETE: `delete_item()` over `wp_admin_delete_term()` ([`delete::delete_term`]).
//! - [`bulk`] is `terms/bulk` POST: `bulk_items()` over `wp_admin_deletable_term_ids()` and `wp_admin_bulk_terms()`
//!   ([`bulk::deletable_term_ids`], [`bulk::bulk_terms`]) in the `edit-{taxonomy}` screen.
//! - [`answers`] builds a write's answer for its screen (`wp_admin_term_answer()` and the `edit-tags` and `term`
//!   builders); [`list`] the list's query and path; [`redirect`] the referer and the redirect; [`messages`] the
//!   term screens' messages.
//!
//! Patterns: Ports and Adapters (every dependency is a port in `ContentPorts`); Service Locator, optional (the ports
//! are resolved per request by the factory the registrar is given); Interpreter (each route's argument list, read
//! by `speedyspec_admin_content::parse_args`); Strategy (the answer builder per screen, `CORE_BUILDERS` and the
//! plugins' behind `AnswerBuilders`); Template Method (the write bracket, [`write::write`]).

pub mod answers;
pub mod args;
pub mod bulk;
pub mod create;
pub mod delete;
pub mod errors;
pub mod inline;
pub mod list;
pub mod messages;
pub mod permissions;
pub mod redirect;
mod routes;
pub mod taxonomy;
pub mod update;
pub mod write;

use std::rc::Rc;

use speedyspec_admin_content::{ContentOperation, ContentPortsFactory, operation, route_name};
use speedyspec_admin_contracts::{
    AdminRoute, CoreBuilder, PlainRouteHandler, Registrar, RouteHandler,
};
use speedyspec_operation_contracts::Kind;
use speedyspec_rest_contracts::RestMethod;

use args::TermRoute;
use bulk::BulkTerms;
use create::CreateTerm;
use delete::DeleteTerm;
use inline::InlineTerm;
use routes::Pending;
use update::UpdateTerm;

/// `POST terms`: the add form.
pub const TERMS_CREATE: &str = "ss-admin-api/terms-create";
/// `POST terms/bulk`: the list's bulk actions.
pub const TERMS_BULK: &str = "ss-admin-api/terms-bulk";
/// `POST terms/{id}`: the term edit screen's save.
pub const TERMS_UPDATE: &str = "ss-admin-api/terms-update";
/// `DELETE terms/{id}`: delete, from the list or the term edit screen.
pub const TERMS_DELETE: &str = "ss-admin-api/terms-delete";
/// `POST terms/{id}/inline`: Quick Edit.
pub const TERMS_INLINE: &str = "ss-admin-api/terms-inline";
/// `GET terms/search`: the tag boxes' search.
pub const TERMS_SEARCH: &str = "ss-admin-api/terms-search";

/// `wp_admin_term_answer_builders()`'s core builders, by screen.
pub(crate) const CORE_BUILDERS: [CoreBuilder; 2] = [
    CoreBuilder {
        screen: "edit-tags",
        function: "wp_admin_terms_list_answer",
    },
    CoreBuilder {
        screen: "term",
        function: "wp_admin_term_edit_answer",
    },
];

/// A term's route parameter.
const ID: &str = "(?P<id>[\\d]+)";

/// One route-method pair: its name (the operation's), its pattern, its method, its kind, its path parameters, the
/// hooks it fires, and the controller's route it checks as.
struct Pair {
    name: &'static str,
    route: String,
    method: RestMethod,
    kind: Kind,
    path_params: &'static [&'static str],
    hooks: &'static [&'static str],
    term_route: Option<TermRoute>,
    title: &'static str,
    description: &'static str,
}

fn pairs() -> [Pair; 6] {
    const ANSWER: &str = "wp_admin_term_answer_builders";
    const REDIRECT: &str = "redirect_term_location";
    [
        Pair {
            name: TERMS_CREATE,
            route: "/terms".to_owned(),
            method: RestMethod::Post,
            kind: Kind::Command,
            path_params: &[],
            hooks: &[ANSWER, "term_updated_messages"],
            term_route: Some(TermRoute::Create),
            title: "Add a term",
            description: "Adds a term from the add form and answers for the request's screen.",
        },
        Pair {
            name: TERMS_BULK,
            route: "/terms/bulk".to_owned(),
            method: RestMethod::Post,
            kind: Kind::Command,
            path_params: &[],
            hooks: &[
                "current_screen",
                "handle_bulk_actions-edit-{taxonomy}",
                REDIRECT,
            ],
            term_route: Some(TermRoute::Bulk),
            title: "Terms bulk action",
            description: "Runs a bulk action of a terms list (delete, or a plugin's) and answers where to go.",
        },
        Pair {
            name: TERMS_UPDATE,
            route: format!("/terms/{ID}"),
            method: RestMethod::Post,
            kind: Kind::Command,
            path_params: &["id"],
            hooks: &[ANSWER, REDIRECT],
            term_route: Some(TermRoute::Update),
            title: "Save a term",
            description: "Saves a term from its edit screen and answers where it redirects.",
        },
        Pair {
            name: TERMS_DELETE,
            route: format!("/terms/{ID}"),
            method: RestMethod::Delete,
            kind: Kind::Command,
            path_params: &["id"],
            hooks: &[ANSWER, REDIRECT],
            term_route: Some(TermRoute::Delete),
            title: "Delete a term",
            description: "Deletes a term and answers for the request's screen.",
        },
        Pair {
            name: TERMS_INLINE,
            route: format!("/terms/{ID}/inline"),
            method: RestMethod::Post,
            kind: Kind::Command,
            path_params: &["id"],
            hooks: &[ANSWER],
            term_route: Some(TermRoute::Inline),
            title: "Quick Edit a term",
            description: "Saves Quick Edit's fields of a term and answers for the request's screen.",
        },
        Pair {
            name: TERMS_SEARCH,
            route: "/terms/search".to_owned(),
            method: RestMethod::Get,
            kind: Kind::Query,
            path_params: &[],
            hooks: &["term_search_min_chars", "ajax_term_search_results"],
            term_route: None,
            title: "Search terms",
            description: "Answers the names of a taxonomy's terms that match what is typed, as the tag search.",
        },
    ]
}

/// The term routes, registered at the start of every request.
pub fn terms_registrar(_ports: ContentPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        for pair in pairs() {
            let route = AdminRoute {
                name: route_name(pair.name),
                route: pair.route,
                methods: vec![pair.method],
                handler: RouteHandler::Operation(pair.name.into()),
                capability: None,
                hooks: pair.hooks.iter().map(|h| (*h).to_owned()).collect(),
            };
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

/// The term routes as operations: their contracts, with their path parameters declared, and their handlers.
pub fn terms_operations(ports: ContentPortsFactory) -> Vec<ContentOperation> {
    pairs()
        .into_iter()
        .map(|pair| {
            operation(
                pair.name,
                pair.kind,
                pair.title,
                pair.description,
                pair.path_params,
                handler(pair.name, &ports, pair.term_route),
            )
        })
        .collect()
}

/// The handler of the route-method pair `name`: its own once its task has landed, else [`Pending`].
fn handler(
    name: &str,
    ports: &ContentPortsFactory,
    route: Option<TermRoute>,
) -> Rc<dyn PlainRouteHandler> {
    match name {
        TERMS_CREATE => Rc::new(CreateTerm {
            ports: ports.clone(),
        }),
        TERMS_INLINE => Rc::new(InlineTerm {
            ports: ports.clone(),
        }),
        TERMS_UPDATE => Rc::new(UpdateTerm {
            ports: ports.clone(),
        }),
        TERMS_DELETE => Rc::new(DeleteTerm {
            ports: ports.clone(),
        }),
        TERMS_BULK => Rc::new(BulkTerms {
            ports: ports.clone(),
        }),
        _ => Rc::new(Pending {
            ports: ports.clone(),
            route,
        }),
    }
}

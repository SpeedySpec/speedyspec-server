//! `links/bulk` POST: the Links list's bulk actions, as the controller's `bulk_items()` runs them:
//! `wp_admin_bulk_links()` ([`bulk_links`]) in the `link-manager` screen (`wp_admin_bulk_in_screen()`), inside the
//! controller's `write()`, answering where to go (`wp_admin_redirect_target()`).
//!
//! The order is the reference's: the arguments (the REST server's validation), `permissions_check()` (401, 403), the
//! list's query and URL, no action or no ids (back to the list, nothing run, no area needed), the bookmark writes for
//! `delete` (501 before anything runs; a plugin's action needs none), then the action in the screen.
//!
//! `wp_admin_bulk_links()` casts the filter's value with `(string)`: a plugin handler's `WP_Error` throws there, and
//! the controller's `write()` catches it as `link_write_failed` (500), made text once after the write (standing
//! Ruling 4, the cast case). The throw leaves `wp_admin_bulk_in_screen()` (`try`/`finally`, no `catch`), so it wins
//! over a redirect a handler captured before it.
//!
//! Patterns: Transaction Script ([`bulk_links`], after the reference function); Template Method (the brackets,
//! `WriteScope::run( "link", .. )` and `BulkActions::in_screen`); Strategy (the action table: the core delete, else
//! the plugins' `handle_bulk_actions-link-manager` filter).

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::urlencode;
use speedyspec_admin_content::errors::{internal, require, text_error};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentPorts, ContentPortsFactory, ScalarQuery, TextRedirects, absint_ids,
    parse_args, php_string,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, BulkHandlers, BulkRun, PlainRouteHandler,
};
use speedyspec_operation_contracts::Value;

use crate::permissions::{can_manage_links, check_links, link_forbidden};
use crate::write::{link_write_failed, write};

/// `_wp_admin_links_transient_args()`: the list's query arguments a bulk action does not carry back.
pub const LINKS_TRANSIENT_ARGS: [&str; 4] =
    ["deleted", "_wpnonce", "_wp_http_referer", "rest_route"];

/// The classic screen the bulk actions run in.
const SCREEN: &str = "link-manager";

/// `_wp_admin_links_list_path( $query )`: `link-manager.php`, with `build_query( urlencode_deep( $query ) )` when
/// the query has arguments (the values encoded, the keys as they are).
pub fn links_list_path(query: &ScalarQuery) -> String {
    if query.is_empty() {
        return "link-manager.php".to_owned();
    }
    let pairs: Vec<String> = query
        .0
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencode(value)))
        .collect();
    format!("link-manager.php?{}", pairs.join("&"))
}

/// `wp_admin_bulk_links( $action, $link_ids, $location )`, run in the screen: `manage_links` checked again
/// (`link_forbidden`, 403); `delete` deletes each id (its result not looked at) and answers the location with
/// `deleted=` the count of ids given; any other action answers `(string) apply_filters(
/// 'handle_bulk_actions-link-manager', $location, $action, $link_ids )`, the ids as the form posts them (strings).
///
/// A delete the links port cannot finish is the controller's caught `Throwable`, `link_write_failed` (500), stopping
/// the batch; so is a handler's `WP_Error`, whose `(string)` cast throws.
pub fn bulk_links(
    p: &ContentPorts,
    user: Option<u64>,
    action: &str,
    ids: &[String],
    location: &str,
    handlers: &dyn BulkHandlers,
) -> Result<Value, AdminError> {
    if !can_manage_links(p, user) {
        return Err(link_forbidden(p));
    }

    if action == "delete" {
        let writes = require(&p.bookmark_writes, "links")?;
        for id in ids {
            // `(int) $link_id` of an id the route made from `absint()`.
            let id = id.parse::<u64>().unwrap_or(0);
            writes.delete(id).map_err(|_| link_write_failed(p))?;
        }
        return Ok(Value::String(p.helpers.add_query_arg(
            &[("deleted".to_owned(), ids.len().to_string())],
            location,
        )));
    }

    let given = Value::List(ids.iter().map(|id| Value::from(id.as_str())).collect());
    let filtered = handlers
        .apply(&[Value::from(location), Value::from(action), given])
        .map_err(|refusal| match refusal {
            // `(string)` of a `WP_Error` throws; `write()` catches it.
            AdminError::Handler { .. } => link_write_failed(p),
            other => other,
        })?;
    Ok(Value::String(php_string(&filtered)))
}

/// The route's arguments: `action` (required), `ids` (integers, default `[]`), `list` (an object, default `[]`).
fn specs() -> [ArgSpec; 3] {
    [
        ArgSpec::new("action", ArgType::String).required(),
        ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer))))
            .default(Value::List(Vec::new())),
        ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
    ]
}

/// `links/bulk` POST: the arguments (400), `permissions_check()` (401, 403), then the bulk action and the answer: a
/// write error made text once; else a handler's redirect as it is; else the result (a non-empty string, or the
/// list).
pub(crate) struct BulkLinks {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for BulkLinks {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_links(&p, call)?;
        let user = call.user;

        let h = p.helpers.as_ref();
        let action = args.get("action").map(php_string).unwrap_or_default();
        let list = match args.get("list") {
            Some(list @ (Value::List(_) | Value::Map(_))) => ScalarQuery::from_list(list),
            _ => ScalarQuery::default(),
        }
        .without(&LINKS_TRANSIENT_ARGS);
        let path = h.admin_url(&links_list_path(&list));
        let ids: Vec<String> = absint_ids(args.get("ids").unwrap_or(&Value::Null))
            .iter()
            .map(u64::to_string)
            .collect();

        // As link-manager.php: without an action and links, the list.
        if action.is_empty() || action == "-1" || ids.is_empty() {
            return Ok(AdminReply::ok(
                redirect_target(&path, &path, &TextRedirects(h)).to_value(),
            ));
        }

        let base = h.admin_url("link-manager.php");
        // Every port the action calls, before anything runs: a plugin's action calls none.
        if action == "delete" {
            require(&p.bookmark_writes, "links")?;
        }

        // What the screen gave: the run's result and a handler's captured redirect.
        let mut done: Option<(Value, Option<String>)> = None;
        write(&p, &mut || {
            let BulkRun { result, redirect } =
                p.bulk.in_screen(SCREEN, &list.0, None, &mut |handlers| {
                    bulk_links(&p, user, &action, &ids, &base, handlers)
                })?;
            // A failure thrown in the screen (`link_write_failed`) leaves `wp_admin_bulk_in_screen()` and is caught
            // by `write()`, so the redirect a handler captured before it is lost. The one error
            // `wp_admin_bulk_links()` returns (`link_forbidden`) comes before any handler runs, so it never meets a
            // redirect either: both answer as the write's error.
            done = Some((result?, redirect));
            Ok(Value::Null)
        })
        .map_err(|refused| text_error(&p, refused))?;

        let Some((result, redirect)) = done else {
            // Unreachable with a real `WriteScope`, which always runs the write: a bracket that answered without
            // running it is a port's failure (500).
            return Err(internal(&p));
        };
        let target =
            |url: &str| AdminReply::ok(redirect_target(url, &base, &TextRedirects(h)).to_value());
        if let Some(redirect) = redirect {
            return Ok(target(&redirect));
        }
        let url = match result {
            Value::String(url) if !url.is_empty() => url,
            _ => base.clone(),
        };
        Ok(target(&url))
    }
}

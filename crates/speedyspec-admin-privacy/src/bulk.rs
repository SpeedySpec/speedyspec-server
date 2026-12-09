//! `POST ss-admin-api/v1/privacy/requests/bulk` (`ss-admin-api/privacy-requests-bulk`, plain; `bulk_items()`): a bulk
//! action of the request lists, and their Complete request and Remove request row links, as
//! `WP_Privacy_Requests_Table::process_bulk_action()` runs them ([`bulk_requests`]), answered with the notices and
//! the list.
//!
//! Each action is a Strategy ([`BulkAction`]): `resend` and `complete` go through the privacy area, `delete` through
//! `wp_delete_post()` (posts only, so it works while the privacy area is unbound). Every id is checked before
//! anything changes: one that is not a request of the screen's type refuses the batch.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::area::RouteArgs;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_posts_contracts::{PostReturn, PostWrites};
use speedyspec_wp_privacy_contracts::{RequestId, RequestType, UserRequests};

use crate::answer::answer;
use crate::errors::{AREA, checked, halt, internal, run_write, unavailable, write_failed};
use crate::ids::request_ids;
use crate::permissions::permissions_check;
use crate::{PrivacyNotice, PrivacyPorts, PrivacyPortsFactory, REQUEST_TYPES};

/// The setting (and code) of the bulk actions' notices.
const BULK_ACTION: &str = "bulk_action";

/// The handler of `ss-admin-api/privacy-requests-bulk`.
pub(crate) struct BulkRequests {
    pub ports: PrivacyPortsFactory,
}

impl PlainRouteHandler for BulkRequests {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let mut args = RouteArgs::new(p.helpers.as_ref(), call);
        let kind = args.one_of("type", &REQUEST_TYPES, true);
        let action = args.required_text("action");
        let ids = args.integers("ids");
        let query = args.object("query");
        if let Err(refused) = args.finish() {
            return Ok(refused);
        }
        // The arguments check gives a type.
        let Some(kind) = kind.as_deref().and_then(RequestType::parse) else {
            return Err(internal(&p));
        };
        permissions_check(&p, call.user, Some(kind))?;

        // Classic has no hook that runs a plugin's bulk action from the request (a gap).
        let Some(action) = BulkAction::parse(&action) else {
            return Err(error(
                "privacy_bulk_unknown",
                p.helpers.translate("Invalid personal data action."),
                400,
            ));
        };
        let ids = request_ids(
            &p,
            kind,
            &Value::List(ids.into_iter().map(Value::Int).collect()),
        )?;
        // No ids answer the list without running anything, as the list table returns without them.
        if ids.is_empty() {
            return checked(&p, Ok(answer(&p, kind, &[], &query)));
        }
        let ports = action.ports(&p)?;

        let mut notices = Vec::new();
        run_write(&p, &mut || {
            notices = bulk_requests(&p, &ports, &ids)?;
            Ok(Value::Bool(true))
        })?;
        checked(&p, Ok(answer(&p, kind, &notices, &query)))
    }
}

/// A bulk action of the request lists (`WP_Privacy_Requests_Table::get_bulk_actions()`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BulkAction {
    Resend,
    Complete,
    Delete,
}

/// An action with the port it writes through.
pub(crate) enum BulkPorts {
    Resend(std::rc::Rc<dyn UserRequests>),
    Complete(std::rc::Rc<dyn UserRequests>),
    Delete(std::rc::Rc<dyn PostWrites>),
}

impl BulkAction {
    /// `resend`, `complete` or `delete`; any other is unknown.
    pub(crate) fn parse(action: &str) -> Option<Self> {
        match action {
            "resend" => Some(Self::Resend),
            "complete" => Some(Self::Complete),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }

    /// The port the action needs: unbound, 501 `privacy` (resend, complete) or `posts` (delete).
    fn ports(self, p: &PrivacyPorts) -> Result<BulkPorts, AdminError> {
        match self {
            Self::Resend | Self::Complete => {
                let requests = p.requests.clone().ok_or_else(|| unavailable(AREA))?;
                Ok(if self == Self::Resend {
                    BulkPorts::Resend(requests)
                } else {
                    BulkPorts::Complete(requests)
                })
            }
            Self::Delete => Ok(BulkPorts::Delete(
                p.post_writes.clone().ok_or_else(|| unavailable("posts"))?,
            )),
        }
    }
}

/// `wp_admin_privacy_bulk_requests( $action, $request_ids )`: the notices, with the counts and plurals of classic.
/// Resend counts what failed and what was sent; Complete always gives its notice, counting only those completed;
/// Delete deletes each with `wp_delete_post( $id, true )`, counting what failed and what was deleted. A port's
/// failure is `privacy_write_failed`.
pub(crate) fn bulk_requests(
    p: &PrivacyPorts,
    action: &BulkPorts,
    ids: &[u64],
) -> Result<Vec<PrivacyNotice>, AdminError> {
    let mut notices = Vec::new();
    let mut count = 0;
    let mut failures = 0;
    let plural = |single: &str, plural: &str, n: u64| {
        p.privacy_helpers
            .translate_plural(single, plural, n)
            .replacen("%d", &n.to_string(), 1)
    };
    match action {
        BulkPorts::Resend(requests) => {
            for id in ids {
                halt(p)?;
                match requests
                    .resend(RequestId(*id))
                    .map_err(|_| write_failed(p))?
                {
                    Ok(()) => count += 1,
                    Err(_) => failures += 1,
                }
            }
            if failures > 0 {
                notices.push(PrivacyNotice::error(
                    BULK_ACTION,
                    plural(
                        "%d confirmation request failed to resend.",
                        "%d confirmation requests failed to resend.",
                        failures,
                    ),
                ));
            }
            if count > 0 {
                notices.push(PrivacyNotice::success(
                    BULK_ACTION,
                    plural(
                        "%d confirmation request re-sent successfully.",
                        "%d confirmation requests re-sent successfully.",
                        count,
                    ),
                ));
            }
        }
        BulkPorts::Complete(requests) => {
            for id in ids {
                halt(p)?;
                if requests
                    .complete(RequestId(*id))
                    .map_err(|_| write_failed(p))?
                    .is_ok()
                {
                    count += 1;
                }
            }
            notices.push(PrivacyNotice::success(
                BULK_ACTION,
                plural(
                    "%d request marked as complete.",
                    "%d requests marked as complete.",
                    count,
                ),
            ));
        }
        BulkPorts::Delete(posts) => {
            for id in ids {
                halt(p)?;
                let deleted = posts
                    .delete(*id as i64, true)
                    .map_err(|_| write_failed(p))?;
                if truthy(&deleted) {
                    count += 1;
                } else {
                    failures += 1;
                }
            }
            if failures > 0 {
                notices.push(PrivacyNotice::error(
                    BULK_ACTION,
                    plural(
                        "%d request failed to delete.",
                        "%d requests failed to delete.",
                        failures,
                    ),
                ));
            }
            if count > 0 {
                notices.push(PrivacyNotice::success(
                    BULK_ACTION,
                    plural(
                        "%d request deleted successfully.",
                        "%d requests deleted successfully.",
                        count,
                    ),
                ));
            }
        }
    }
    Ok(notices)
}

/// What `wp_delete_post()` returned, as `if ( wp_delete_post( … ) )` reads it.
fn truthy(deleted: &PostReturn) -> bool {
    match deleted {
        PostReturn::Post(_) => true,
        PostReturn::Value(value) => !is_empty(value),
    }
}

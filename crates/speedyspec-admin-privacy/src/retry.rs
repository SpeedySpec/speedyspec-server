//! `POST ss-admin-api/v1/privacy/requests/{id}/retry` (`ss-admin-api/privacy-requests-retry`, plain;
//! `retry_item()`): the Retry button of a failed request, as the screen runs it ([`retry_request`]), answered with
//! its notice and the list.
//!
//! The type is the body's, else the request's own (its `post_name`); the permission is that type's, before the id
//! is checked to be a request of that type.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::area::RouteArgs;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::{RequestId, UserRequests};

use crate::answer::answer;
use crate::errors::{AREA, checked, halt, invalid_request, run_write, unavailable, write_failed};
use crate::ids::{request_ids, request_type};
use crate::permissions::permissions_check;
use crate::{PrivacyNotice, PrivacyPorts, PrivacyPortsFactory, REQUEST_TYPES, route_id};

/// The setting (and code) of Retry's notice.
const RETRY: &str = "privacy_action_email_retry";

/// The handler of `ss-admin-api/privacy-requests-retry`.
pub(crate) struct RetryRequest {
    pub ports: PrivacyPortsFactory,
}

impl PlainRouteHandler for RetryRequest {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let mut args = RouteArgs::new(p.helpers.as_ref(), call);
        let _type = args.one_of("type", &REQUEST_TYPES, false);
        let query = args.object("query");
        if let Err(refused) = args.finish() {
            return Ok(refused);
        }
        // A type that cannot be worked out (posts unbound, or a post that cannot be read): the check that needs no
        // type answers first, as `permissions_check()` with no type (signed out 401; neither screen allowed 403),
        // then the read's 501 or 500.
        let kind = match request_type(&p, call) {
            Ok(kind) => kind,
            Err(failed) => {
                permissions_check(&p, call.user, None)?;
                return Err(failed);
            }
        };
        permissions_check(&p, call.user, kind)?;
        // No type: an id that is no request, refused as `wp_admin_privacy_request_ids( '', … )` refuses it.
        let Some(kind) = kind else {
            return Err(invalid_request(&p));
        };
        let ids = request_ids(&p, kind, &Value::Int(route_id(call)))?;
        let Some(requests) = p.requests.clone() else {
            return Err(unavailable(AREA));
        };
        let mut notices = Vec::new();
        run_write(&p, &mut || {
            notices = retry_request(&p, requests.as_ref(), ids[0])?;
            Ok(Value::Bool(true))
        })?;
        checked(&p, Ok(answer(&p, kind, &notices, &query)))
    }
}

/// `wp_admin_privacy_retry_request( $request_id )`: `_wp_privacy_resend_request()`, and its one notice (success, or
/// the resend's error text). A port's failure is `privacy_write_failed`.
pub(crate) fn retry_request(
    p: &PrivacyPorts,
    requests: &dyn UserRequests,
    id: u64,
) -> Result<Vec<PrivacyNotice>, AdminError> {
    halt(p)?;
    let notice = match requests
        .resend(RequestId(id))
        .map_err(|_| write_failed(p))?
    {
        Ok(()) => PrivacyNotice::success(
            RETRY,
            p.helpers
                .translate("Confirmation request sent again successfully."),
        ),
        Err(refused) => PrivacyNotice::error(RETRY, refused.message),
    };
    Ok(vec![notice])
}

//! `POST ss-admin-api/v1/privacy/requests` (`ss-admin-api/privacy-requests-create`, plain; `create_item()`): Add, as
//! the screen's form does ([`add_request`]), answered with its notices and the list.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::area::RouteArgs;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::{RequestId, RequestType, UserRequests};
use speedyspec_wp_users_contracts::UserField;

use crate::answer::answer;
use crate::errors::{AREA, checked, halt, internal, run_write, unavailable, write_failed};
use crate::permissions::permissions_check;
use crate::{PrivacyNotice, PrivacyPorts, PrivacyPortsFactory, REQUEST_TYPES};

/// The setting (and code) of Add's notices about the requester.
const REQUESTER: &str = "username_or_email_for_privacy_request";

/// The handler of `ss-admin-api/privacy-requests-create`.
pub(crate) struct AddRequest {
    pub ports: PrivacyPortsFactory,
}

impl PlainRouteHandler for AddRequest {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let mut args = RouteArgs::new(p.helpers.as_ref(), call);
        let kind = args.one_of("type", &REQUEST_TYPES, true);
        let user = args.required_text("user");
        let confirm = args.boolean("confirm", false);
        let query = args.object("query");
        if let Err(refused) = args.finish() {
            return Ok(refused);
        }
        // The arguments check gives a type.
        let Some(kind) = kind.as_deref().and_then(RequestType::parse) else {
            return Err(internal(&p));
        };
        permissions_check(&p, call.user, Some(kind))?;
        let Some(requests) = p.requests.clone() else {
            return Err(unavailable(AREA));
        };
        let mut notices = Vec::new();
        run_write(&p, &mut || {
            notices = add_request(&p, requests.as_ref(), kind.as_str(), &user, confirm)?;
            Ok(Value::Bool(true))
        })?;
        checked(&p, Ok(answer(&p, kind, &notices, &query)))
    }
}

/// `wp_admin_privacy_add_request( $action_type, $username_or_email, $send_confirmation )`: the notices.
///
/// As classic: both inputs through `sanitize_text_field()`; a type the area does not list adds its notice and goes
/// on (`wp_create_user_request()` then refuses it with its own); a username is looked up by login for its email
/// address (the users area unbound is 501 `users`); a pending request is sent its confirmation, the mail's result not
/// checked. A port's failure is `privacy_write_failed`.
pub(crate) fn add_request(
    p: &PrivacyPorts,
    requests: &dyn UserRequests,
    action_type: &str,
    username_or_email: &str,
    send_confirmation: bool,
) -> Result<Vec<PrivacyNotice>, AdminError> {
    let mut notices = Vec::new();
    let action_type = p.helpers.sanitize_text_field(action_type);
    let username_or_email = p.helpers.sanitize_text_field(username_or_email);
    let status = if send_confirmation {
        "pending"
    } else {
        "confirmed"
    };

    if !requests.action_types().contains(&action_type) {
        notices.push(PrivacyNotice::error(
            "action_type",
            p.helpers.translate("Invalid personal data action."),
        ));
    }

    let email = if p.privacy_helpers.is_email(&username_or_email) {
        username_or_email
    } else {
        let Some(users) = &p.users else {
            return Err(unavailable("users"));
        };
        match users
            .user_by(UserField::Login, username_or_email.as_bytes())
            .map_err(|_| write_failed(p))?
        {
            Some(user) => String::from_utf8_lossy(&user.email).into_owned(),
            None => {
                notices.push(PrivacyNotice::error(
                    REQUESTER,
                    p.helpers.translate(
                        "Unable to add this request. A valid email address or username must be supplied.",
                    ),
                ));
                String::new()
            }
        }
    };

    // `empty( $email_address )`.
    if email.is_empty() || email == "0" {
        return Ok(notices);
    }

    halt(p)?;
    let created = requests
        .create(&email, &action_type, status)
        .map_err(|_| write_failed(p))?;
    let request: RequestId = match created {
        Err(refused) => {
            notices.push(PrivacyNotice::error(REQUESTER, refused.message));
            return Ok(notices);
        }
        Ok(None) => {
            notices.push(PrivacyNotice::error(
                REQUESTER,
                p.helpers
                    .translate("Unable to initiate confirmation request."),
            ));
            return Ok(notices);
        }
        Ok(Some(request)) => request,
    };

    let message = if send_confirmation {
        // As classic, the mail's result is not checked.
        halt(p)?;
        let _sent = requests.send(request).map_err(|_| write_failed(p))?;
        "Confirmation request initiated successfully."
    } else {
        "Request added successfully."
    };
    notices.push(PrivacyNotice::success(
        REQUESTER,
        p.helpers.translate(message),
    ));
    Ok(notices)
}

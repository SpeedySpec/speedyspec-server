//! `DELETE ss-admin-api/v1/users/me/email-change` (operation `ss-admin-api/users-email-change-dismiss`;
//! `dismiss_email_change()`, `wp_admin_dismiss_email_change()`): cancels the current user's pending email change, as
//! the `dismiss` link of `user-edit.php` does, and answers where it redirects, `profile.php?updated=true`.
//!
//! An operation: its permission check fires `enable_edit_any_user_configuration` on a network.
//!
//! Also the request half, [`request_email_change`] (`wp_admin_request_email_change()`), which the Profile save runs
//! for one's own new address.

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_meta_contracts::{MetaKey, ObjectId};
use speedyspec_wp_users_contracts::UserId;

use crate::errors::{FormErrors, checked, failed, run_write, unavailable, write_failed};
use crate::form::php_truthy;
use crate::permissions::check_user_edit;
use crate::{UsersPorts, UsersPortsFactory, php_text, user_by_id, user_meta_type};

/// The handler of `ss-admin-api/users-email-change-dismiss`.
pub(crate) struct EmailChangeDismiss {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for EmailChangeDismiss {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = dismiss(&p, call.user);
        checked(&p, answer.map(AdminReply::ok))
    }
}

/// `dismiss_email_change_permissions_check()` (`check_user_edit( get_current_user_id() )`), the dismissal inside the
/// write scope ([`run_write`]), then
/// `wp_admin_redirect_target( add_query_arg( updated=true, self_admin_url( 'profile.php' ) ), admin_url( 'profile.php' ) )`.
fn dismiss(p: &UsersPorts, user: Option<u64>) -> Result<Value, AdminError> {
    let current = user.and_then(|u| i64::try_from(u).ok()).unwrap_or(0);
    check_user_edit(p, user, current, None)?;
    run_write(p, &mut || {
        dismiss_email_change(p, ObjectId(current as u64))?;
        Ok(Value::Bool(true))
    })?;
    let url = p
        .helpers
        .add_query_arg("updated", "true", &p.people.self_admin_url("profile.php"));
    let fallback = p.helpers.admin_url_to("profile.php");
    Ok(redirect_target(&url, &fallback, p.helpers.as_ref()).to_value())
}

/// `wp_admin_dismiss_email_change( $user_id )`: `delete_user_meta( $user_id, '_new_email' )`.
fn dismiss_email_change(p: &UsersPorts, user: ObjectId) -> Result<(), AdminError> {
    p.meta
        .delete(
            &user_meta_type(),
            user,
            &MetaKey::from("_new_email"),
            None,
            false,
        )
        .map(drop)
        .map_err(|_| write_failed(p))
}

/// The confirmation mail's text, untranslated (`wp_admin_request_email_change()`).
const EMAIL_TEXT: &str = "Howdy ###USERNAME###,

You recently requested to have the email address on your account changed.

If this is correct, please click on the following link to change it:
###ADMIN_URL###

You can safely ignore and delete this email if you do not want to
take this action.

This email has been sent to ###EMAIL###

Regards,
All at ###SITENAME###
###SITEURL###";

/// `wp_admin_request_email_change( $user_id, $email )` for the current user `current`: asks them to confirm a new
/// address. Nothing happens for another user, or the address they have. An invalid or taken address answers the
/// `user_email` error (field `email`); a taken one also cancels a pending change. Otherwise `_new_email` is stored
/// (`hash` = `md5( $email . time() . wp_rand() )`, `newemail`) and the confirmation is mailed, its text through
/// `new_user_email_content`.
///
/// `Mailer` unbound answers 501 `mail` before anything is stored: a link that is never mailed is never left behind.
/// Run it inside the write scope.
pub(crate) fn request_email_change(
    p: &UsersPorts,
    current: UserId,
    target: i64,
    email: &str,
) -> Result<Result<(), FormErrors>, AdminError> {
    if current.0 == 0 || current.0 != target {
        return Ok(Ok(()));
    }
    let Some(me) = user_by_id(p, current.0)? else {
        return Ok(Ok(()));
    };
    if me.email == email.as_bytes() {
        return Ok(Ok(()));
    }
    let refused = |message: &str| {
        let mut errors = FormErrors::default();
        errors.add("user_email", p.helpers.translate(message), Some("email"));
        errors
    };
    if !p.people.is_email(email) {
        return Ok(Err(refused(
            "<strong>Error:</strong> The email address is not correct.",
        )));
    }
    let Some(writes) = p.writes.clone() else {
        return Err(unavailable("users"));
    };
    let owner = writes
        .email_exists(&PhpValue::Str(email.as_bytes().to_vec()))
        .map_err(|_| write_failed(p))?;
    let owner = from_hook_value(&owner).map_err(|_| write_failed(p))?;
    let key = MetaKey::from("_new_email");
    let object = ObjectId(current.0 as u64);
    if php_truthy(&owner) {
        p.meta
            .delete(&user_meta_type(), object, &key, None, false)
            .map_err(|_| write_failed(p))?;
        return Ok(Err(refused(
            "<strong>Error:</strong> The email address is already used.",
        )));
    }
    let Some(mailer) = p.mailer.clone() else {
        return Err(unavailable("mail"));
    };

    let hash = md5_hex(format!("{email}{}{}", p.people.now(), p.people.wp_rand()).as_bytes());
    let text = |s: &str| PhpValue::Str(s.as_bytes().to_vec());
    let new_user_email = PhpValue::Array(vec![
        (PhpKey::Str(b"hash".to_vec()), text(&hash)),
        (PhpKey::Str(b"newemail".to_vec()), text(email)),
    ]);
    p.meta
        .update(&user_meta_type(), object, &key, new_user_email, None)
        .map_err(|_| write_failed(p))?;

    let blogname = p
        .options
        .get_option("blogname", None)
        .ok()
        .and_then(|v| from_hook_value(&v).ok())
        .map(|v| php_text(&v))
        .unwrap_or_default();
    let sitename = p.people.wp_specialchars_decode(&blogname);
    let content = p
        .hooks
        .apply_filters(
            "new_user_email_content",
            &[
                Value::from(p.helpers.translate(EMAIL_TEXT)),
                Value::map([
                    ("hash", Value::from(hash.as_str())),
                    ("newemail", Value::from(email)),
                ]),
            ],
        )
        .map_err(|failure| failed(p, failure))?;
    let content = match content {
        Value::String(text) => text,
        Value::Int(n) => n.to_string(),
        _ => String::new(),
    };
    let admin_url = p.helpers.esc_url(
        &p.people
            .self_admin_url(&format!("profile.php?newuseremail={hash}")),
    );
    let content = content
        .replace("###USERNAME###", &String::from_utf8_lossy(&me.login))
        .replace("###ADMIN_URL###", &admin_url)
        .replace("###EMAIL###", email)
        .replace("###SITENAME###", &sitename)
        .replace("###SITEURL###", &p.helpers.home_url(""));
    let subject = p
        .helpers
        .translate("[%s] Email Change Request")
        .replacen("%s", &sitename, 1);
    mailer
        .mail(&text(email), &text(&subject), &text(&content), &text(""))
        .map_err(|_| write_failed(p))?;
    Ok(Ok(()))
}

/// PHP's `md5( $text )`: 32 lowercase hexadecimal characters.
fn md5_hex(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

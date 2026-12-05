//! `send_confirmation_on_profile_email()` and `new_user_email_admin_notice()` (user.php L3898-L4041).

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_users_contracts::UserError;

use super::insert::{identical, replace};
use super::register::update_meta;
use super::{
    UserWriteSteps, UserWritingPorts, addslashes, email_exists, field, filter, key, now, option,
    text,
};
use crate::php::{hv, pv, sprintf, truthy};
use crate::user_query::md5_hex;

/// The confirmation mail (user.php L3962-L3978).
const CONFIRMATION_TEXT: &str = "Howdy ###USERNAME###,\n\nYou recently requested to have the email address on your \
account changed.\n\nIf this is correct, please click on the following link to change it:\n###ADMIN_URL###\n\nYou can \
safely ignore and delete this email if you do not want to\ntake this action.\n\nThis email has been sent to \
###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###";

/// `send_confirmation_on_profile_email( $user_id )`: `false` when the current user isn't `$user_id`; otherwise
/// `null`, with `$_POST['email']` and the `$errors` global as RC2 leaves them.
pub fn send_confirmation_on_profile_email(
    user_id: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<PhpValue, UserError> {
    let read = &ports.read;
    let mut user_id = user_id.clone();
    if is_empty(&user_id)
        && let Some(posted) = ports
            .request
            .post("user_id")?
            .filter(|v| !matches!(v, PhpValue::Null))
    {
        user_id = PhpValue::Int(to_php_int(&posted).abs());
    }
    let current = ports.current.current()?;
    let mut errors = ports.request.global("errors")?;
    let is_object = pv(&errors).is_none_or(|v| matches!(v, PhpValue::Object { .. }));
    if !is_object {
        errors = ports.errors.new_error()?;
        ports.request.set_global("errors", &errors)?;
    }
    let current_id = steps.prop(&current, "ID")?;
    if current_id == PhpValue::Int(0)
        || !identical(&current_id, &PhpValue::Int(to_php_int(&user_id)))
    {
        return Ok(PhpValue::Bool(false));
    }
    let current_email = steps.prop(&current, "user_email")?;
    let posted = ports.request.post("email")?.unwrap_or(PhpValue::Null);
    if identical(&current_email, &posted) {
        return Ok(PhpValue::Null);
    }
    let form_field = PhpValue::Array(vec![(key("form-field"), text(b"email"))]);
    if is_empty(&read.formatting.is_email(&posted)?) {
        let message = read.translator.translate(
            "<strong>Error:</strong> The email address is not correct.",
            None,
        )?;
        ports.errors.add(
            &errors,
            "user_email",
            &text(message.as_bytes()),
            &form_field,
        )?;
        ports
            .request
            .set_post("email", &text(&addslashes(&to_php_string(&current_email))))?;
        return Ok(PhpValue::Null);
    }
    let current_int = to_php_int(&current_id);
    if truthy(&email_exists(&posted, steps, ports)?) {
        let message = read.translator.translate(
            "<strong>Error:</strong> The email address is already used.",
            None,
        )?;
        ports.errors.add(
            &errors,
            "user_email",
            &text(message.as_bytes()),
            &form_field,
        )?;
        let user =
            MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))?;
        read.meta
            .delete(
                &user,
                ObjectId(current_int.max(0) as u64),
                &MetaKey::new(b"_new_email".to_vec()),
                None,
                false,
            )
            .map_err(|e| UserError::Hook(e.to_string()))?;
        ports
            .request
            .set_post("email", &text(&addslashes(&to_php_string(&current_email))))?;
        return Ok(PhpValue::Null);
    }
    let mut seed = to_php_string(&posted);
    seed.extend_from_slice(now(read)?.to_string().as_bytes());
    seed.extend_from_slice(&to_php_string(&ports.passwords.rand()?));
    let hash = md5_hex(&seed);
    let new_user_email = PhpValue::Array(vec![
        (key("hash"), text(hash.as_bytes())),
        (key("newemail"), posted.clone()),
    ]);
    update_meta(ports, current_int, b"_new_email", new_user_email.clone())?;
    let sitename = to_php_string(
        &read
            .formatting
            .specialchars_decode(&option(ports, "blogname")?)?,
    );
    let body = read.translator.translate(CONFIRMATION_TEXT, None)?;
    let content = filter(
        read,
        "new_user_email_content",
        HookValue::Str(body),
        vec![hv(&new_user_email)],
    )?;
    let mut content = to_php_string(&pv(&content).unwrap_or(PhpValue::Null));
    let mut path = b"profile.php?newuseremail=".to_vec();
    path.extend_from_slice(hash.as_bytes());
    let admin_url = to_php_string(
        &read
            .formatting
            .esc_url(&ports.urls.self_admin_url(&path)?)?,
    );
    content = replace(
        &content,
        b"###USERNAME###",
        &to_php_string(&steps.prop(&current, "user_login")?),
    );
    content = replace(&content, b"###ADMIN_URL###", &admin_url);
    content = replace(&content, b"###EMAIL###", &to_php_string(&posted));
    content = replace(&content, b"###SITENAME###", &sitename);
    content = replace(
        &content,
        b"###SITEURL###",
        &to_php_string(&ports.urls.home_url()?),
    );
    let subject = read
        .translator
        .translate("[%s] Email Change Request", None)?;
    let subject = sprintf(subject.as_bytes(), &[&sitename])?;
    ports
        .mailer
        .mail(&posted, &text(&subject), &text(&content), &text(b""))?;
    ports.request.set_post("email", &current_email)?;
    Ok(PhpValue::Null)
}

/// `new_user_email_admin_notice()`: on `profile.php`, the pending address and a cancel link, through
/// `wp_admin_notice()`.
pub fn new_user_email_admin_notice(ports: &UserWritingPorts) -> Result<(), UserError> {
    let read = &ports.read;
    let pagenow = pv(&ports.request.global("pagenow")?).unwrap_or(PhpValue::Null);
    if pagenow != text(b"profile.php") {
        return Ok(());
    }
    let id = ports.current.id()?;
    let user = MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))?;
    let email = read
        .meta
        .get(
            &user,
            ObjectId(id.max(0) as u64),
            Some(&MetaKey::new(b"_new_email".to_vec())),
            true,
        )
        .map_err(|e| UserError::Hook(e.to_string()))?;
    if is_empty(&email) {
        return Ok(());
    }
    let newemail = field(&email, "newemail").cloned().unwrap_or(PhpValue::Null);
    let format = read.translator.translate(
        "Your email address has not been updated yet. Please check your inbox at %s for a confirmation email.",
        None,
    )?;
    let mut code = b"<code>".to_vec();
    code.extend_from_slice(&to_php_string(&read.formatting.esc_html(&newemail)?));
    code.extend_from_slice(b"</code>");
    let mut message = sprintf(format.as_bytes(), &[&code])?;
    let dismiss = format!("profile.php?dismiss={id}_new_email");
    let url = ports.urls.nonce_url(
        &ports.urls.self_admin_url(dismiss.as_bytes())?,
        format!("dismiss-{id}_new_email").as_bytes(),
    )?;
    let url = to_php_string(&read.formatting.esc_url(&url)?);
    let cancel = read
        .translator
        .translate("Cancel request", Some("user email change"))?;
    message.extend_from_slice(b" <a href=\"");
    message.extend_from_slice(&url);
    message.extend_from_slice(b"\">");
    message.extend_from_slice(cancel.as_bytes());
    message.extend_from_slice(b"</a>");
    ports.admin_notices.admin_notice(
        &text(&message),
        &PhpValue::Array(vec![(PhpKey::Str(b"type".to_vec()), text(b"info"))]),
    )
}

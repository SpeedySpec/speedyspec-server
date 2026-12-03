//! `register_new_user()` and `wp_send_new_user_notifications()` (user.php L3580-L3712).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_users_contracts::UserError;

use super::insert::replace;
use super::{
    UserWriteSteps, UserWritingPorts, action, create_user, email_exists, filter, option, text,
    username_exists, validate_username,
};
use crate::php::{hv, pv, truthy};

/// `$errors->add( $code, __( $message ) )`.
fn add(
    ports: &UserWritingPorts,
    errors: &HookValue,
    code: &str,
    message: &[u8],
) -> Result<(), UserError> {
    ports
        .errors
        .add(errors, code, &text(message), &PhpValue::Null)
}

/// `__( $message )` as bytes.
fn tr(ports: &UserWritingPorts, message: &str) -> Result<Vec<u8>, UserError> {
    Ok(ports.read.translator.translate(message, None)?.into_bytes())
}

/// `update_user_meta( $user_id, $key, $value )`.
pub(crate) fn update_meta(
    ports: &UserWritingPorts,
    user_id: i64,
    key: &[u8],
    value: PhpValue,
) -> Result<(), UserError> {
    let user = MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))?;
    ports
        .read
        .meta
        .update(
            &user,
            ObjectId(user_id.max(0) as u64),
            &MetaKey::new(key.to_vec()),
            value,
            None,
        )
        .map(|_| ())
        .map_err(|e| UserError::Hook(e.to_string()))
}

/// `register_new_user( $user_login, $user_email )`: the new user's id, or the live `WP_Error` holding every error
/// found, which `register_post` and `registration_errors` receive and may add to.
pub fn register_new_user(
    login: &PhpValue,
    email: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<HookValue, UserError> {
    let read = &ports.read;
    let errors = ports.errors.new_error()?;
    let mut sanitized = read.formatting.sanitize_user(login, false)?;
    let mut user_email =
        pv(&filter(read, "user_registration_email", hv(email), vec![])?).unwrap_or(PhpValue::Null);

    if sanitized == text(b"") {
        add(
            ports,
            &errors,
            "empty_username",
            &tr(ports, "<strong>Error:</strong> Please enter a username.")?,
        )?;
    } else if !truthy(&validate_username(login, ports)?) {
        add(
            ports,
            &errors,
            "invalid_username",
            &tr(
                ports,
                "<strong>Error:</strong> This username is invalid because it uses illegal characters. Please enter a valid username.",
            )?,
        )?;
        sanitized = text(b"");
    } else if truthy(&username_exists(&sanitized, steps, ports)?) {
        add(
            ports,
            &errors,
            "username_exists",
            &tr(
                ports,
                "<strong>Error:</strong> This username is already registered. Please choose another one.",
            )?,
        )?;
    } else {
        let illegal = pv(&filter(
            read,
            "illegal_user_logins",
            hv(&PhpValue::Array(Vec::new())),
            vec![],
        )?)
        .unwrap_or(PhpValue::Null);
        let lower = to_php_string(&sanitized).to_ascii_lowercase();
        let list = match illegal {
            PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
            PhpValue::Null => Vec::new(),
            other => vec![other],
        };
        if list.iter().any(|v| {
            matches!(
                v,
                PhpValue::Str(_) | PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Bool(_)
            ) && to_php_string(v).to_ascii_lowercase() == lower
        }) {
            add(
                ports,
                &errors,
                "invalid_username",
                &tr(
                    ports,
                    "<strong>Error:</strong> Sorry, that username is not allowed.",
                )?,
            )?;
        }
    }

    if user_email == text(b"") {
        add(
            ports,
            &errors,
            "empty_email",
            &tr(
                ports,
                "<strong>Error:</strong> Please type your email address.",
            )?,
        )?;
    } else if is_empty(&read.formatting.is_email(&user_email)?) {
        add(
            ports,
            &errors,
            "invalid_email",
            &tr(
                ports,
                "<strong>Error:</strong> The email address is not correct.",
            )?,
        )?;
        user_email = text(b"");
    } else if truthy(&email_exists(&user_email, steps, ports)?) {
        let format = tr(
            ports,
            "<strong>Error:</strong> This email address is already registered. <a href=\"%s\">Log in</a> with this address or choose another one.",
        )?;
        let url = to_php_string(&read.formatting.esc_url(&ports.urls.login_url()?)?);
        add(
            ports,
            &errors,
            "email_exists",
            &replace(&format, b"%s", &url),
        )?;
    }

    action(
        read,
        "register_post",
        vec![hv(&sanitized), hv(&user_email), errors.clone()],
    )?;
    let errors = filter(
        read,
        "registration_errors",
        errors,
        vec![hv(&sanitized), hv(&user_email)],
    )?;
    if ports.errors.has_errors(&errors)? {
        return Ok(errors);
    }

    let password = ports.passwords.generate(12, false)?;
    let created = create_user(&sanitized, &password, &user_email, steps, ports)?;
    let user_id = match created {
        Ok(id) if id != 0 => id,
        _ => {
            let format = tr(
                ports,
                "<strong>Error:</strong> Could not register you&hellip; please contact the <a href=\"mailto:%s\">site admin</a>!",
            )?;
            let admin = to_php_string(&read.formatting.esc_attr(&option(ports, "admin_email")?)?);
            add(
                ports,
                &errors,
                "registerfail",
                &replace(&format, b"%s", &admin),
            )?;
            return Ok(errors);
        }
    };
    update_meta(
        ports,
        user_id,
        b"default_password_nag",
        PhpValue::Bool(true),
    )?;
    if let Some(lang) = ports.request.cookie("wp_lang")?.filter(|v| !is_empty(v)) {
        let lang = read.formatting.sanitize_text_field(&lang)?;
        let installed = match ports.locales.available_languages()? {
            PhpValue::Array(items) => items.into_iter().any(|(_, v)| v == lang),
            _ => false,
        };
        if installed {
            update_meta(ports, user_id, b"locale", lang)?;
        }
    }
    action(read, "register_new_user", vec![HookValue::Int(user_id)])?;
    Ok(HookValue::Int(user_id))
}

/// `wp_send_new_user_notifications( $user_id, $notify )`: pluggable.php's `wp_new_user_notification( $user_id,
/// null, $notify )`.
pub fn send_new_user_notifications(
    user_id: &PhpValue,
    notify: &PhpValue,
    ports: &UserWritingPorts,
) -> Result<(), UserError> {
    ports.notifier.notify(user_id, notify)
}

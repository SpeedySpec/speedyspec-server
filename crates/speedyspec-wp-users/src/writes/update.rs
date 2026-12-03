//! `wp_update_user( $userdata )` (user.php L2770-L3010) and `_get_additional_user_keys()` (L3055-L3058).

use speedyspec_php_serialize::semantics::{array_merge, set, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_users_contracts::{UserError, UserWriteResult};

use super::insert::{identical, replace};
use super::{
    UserWriteSteps, UserWritingPorts, action, add_magic_quotes, empty_field, field, filter,
    insert_user, isset_field, key, now, option, text, wp_error,
};
use crate::php::{hv, pv, truthy};

/// `2 * DAY_IN_SECONDS`, `auth_cookie_expiration`'s default.
const DEFAULT_COOKIE_LIFE: i64 = 172_800;

/// The password change mail (user.php L2850-L2862).
const PASSWORD_TEXT: &str = "Hi ###USERNAME###,\n\nThis notice confirms that your password was changed on \
###SITENAME###.\n\nIf you did not change your password, please contact the Site Administrator at\n###ADMIN_EMAIL###\n\n\
This email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###";

/// The email change mail (user.php L2908-L2920).
const EMAIL_TEXT: &str = "Hi ###USERNAME###,\n\nThis notice confirms that your email address on ###SITENAME### was \
changed to ###NEW_EMAIL###.\n\nIf you did not change your email, please contact the Site Administrator at\n\
###ADMIN_EMAIL###\n\nThis email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###";

/// The twelve keys `_get_additional_user_keys()` starts with.
const ADDITIONAL_KEYS: [&str; 12] = [
    "first_name",
    "last_name",
    "nickname",
    "description",
    "rich_editing",
    "syntax_highlighting",
    "infinite_scrolling",
    "comment_shortcuts",
    "admin_color",
    "use_ssl",
    "show_admin_bar_front",
    "locale",
];

/// `_get_additional_user_keys( $user )`: the twelve keys, then the contact methods' keys.
pub fn additional_user_keys(
    user: &HookValue,
    steps: &dyn UserWriteSteps,
) -> Result<PhpValue, UserError> {
    let mut keys: Vec<PhpValue> = ADDITIONAL_KEYS.iter().map(|k| text(k.as_bytes())).collect();
    if let PhpValue::Array(methods) = steps.contact_methods(user)? {
        keys.extend(methods.into_iter().map(|(k, _)| match k {
            PhpKey::Str(b) => PhpValue::Str(b),
            PhpKey::Int(n) => PhpValue::Int(n),
        }));
    }
    Ok(PhpValue::Array(
        keys.into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    ))
}

/// `$array[ $name ]` of a mail array, as a string.
fn entry(mail: &PhpValue, name: &str) -> PhpValue {
    field(mail, name).cloned().unwrap_or(PhpValue::Null)
}

/// `sprintf( $subject, $blog_name )` for the subjects' one `%s`.
fn subject(format: &PhpValue, blog_name: &[u8]) -> PhpValue {
    text(&replace(&to_php_string(format), b"%s", blog_name))
}

/// One change mail: the text translated, the filter, the placeholders replaced, then `wp_mail()`.
#[allow(clippy::too_many_arguments)]
fn change_mail(
    ports: &UserWritingPorts,
    hook: &str,
    body: &str,
    subject_text: &str,
    user: &PhpValue,
    userdata: &PhpValue,
    blog_name: &[u8],
    new_email: Option<&PhpValue>,
) -> Result<(), UserError> {
    let read = &ports.read;
    let email = entry(user, "user_email");
    let mail = PhpValue::Array(vec![
        (key("to"), email.clone()),
        (
            key("subject"),
            text(read.translator.translate(subject_text, None)?.as_bytes()),
        ),
        (
            key("message"),
            text(read.translator.translate(body, None)?.as_bytes()),
        ),
        (key("headers"), text(b"")),
    ]);
    let mail = filter(read, hook, hv(&mail), vec![hv(user), hv(userdata)])?;
    let mail = pv(&mail).unwrap_or(PhpValue::Null);
    let mut message = to_php_string(&entry(&mail, "message"));
    let admin_email = to_php_string(&option(ports, "admin_email")?);
    let home = to_php_string(&ports.urls.home_url()?);
    message = replace(
        &message,
        b"###USERNAME###",
        &to_php_string(&entry(user, "user_login")),
    );
    message = replace(&message, b"###ADMIN_EMAIL###", &admin_email);
    if let Some(new_email) = new_email {
        message = replace(&message, b"###NEW_EMAIL###", &to_php_string(new_email));
    }
    message = replace(&message, b"###EMAIL###", &to_php_string(&email));
    message = replace(&message, b"###SITENAME###", blog_name);
    message = replace(&message, b"###SITEURL###", &home);
    ports.mailer.mail(
        &entry(&mail, "to"),
        &subject(&entry(&mail, "subject"), blog_name),
        &text(&message),
        &entry(&mail, "headers"),
    )?;
    Ok(())
}

/// `wp_update_user( $userdata )`, given the array after RC2's object conversion: the stored user and its meta merged
/// under the given fields, a changed password hashed (a hash that can't be made answers `Err`), `wp_insert_user()`,
/// the change mails, the current user's cookie set again with its token, then `wp_update_user`. No session is
/// destroyed, as in RC2.
pub fn update_user(
    userdata: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<UserWriteResult, UserError> {
    let read = &ports.read;
    let userdata_raw = userdata.clone();
    let mut userdata = match userdata {
        PhpValue::Array(items) => items.clone(),
        other => speedyspec_php_serialize::semantics::to_array(other.clone()),
    };
    let id_value = speedyspec_php_serialize::semantics::get(&userdata, "ID").cloned();
    let user_id = id_value.as_ref().map_or(0, to_php_int);
    if user_id == 0 {
        return Ok(Err(wp_error(read, "invalid_user_id", "Invalid user ID.")?));
    }
    let Some(user_obj) = steps.user_data(user_id)? else {
        return Ok(Err(wp_error(read, "invalid_user_id", "Invalid user ID.")?));
    };
    let mut user = match steps.to_array(&user_obj)? {
        PhpValue::Array(items) => items,
        _ => Vec::new(),
    };
    let meta_type =
        MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))?;
    if let PhpValue::Array(keys) = additional_user_keys(&user_obj, steps)? {
        for (_, name) in keys {
            let name = to_php_string(&name);
            let value = read
                .meta
                .get(
                    &meta_type,
                    ObjectId(user_id.max(0) as u64),
                    Some(&MetaKey::new(name.clone())),
                    true,
                )
                .map_err(|e| UserError::Hook(e.to_string()))?;
            set(&mut user, &String::from_utf8_lossy(&name), value);
        }
    }
    let user = add_magic_quotes(&PhpValue::Array(user));

    // L2824-L2842: a changed password, and whether to mail.
    let mut plaintext = None;
    let mut send_password = HookValue::Bool(false);
    let given = PhpValue::Array(userdata.clone());
    if !empty_field(&given, "user_pass")
        && !identical(
            field(&given, "user_pass").unwrap_or(&PhpValue::Null),
            &steps.prop(&user_obj, "user_pass")?,
        )
    {
        let plain = field(&given, "user_pass")
            .cloned()
            .unwrap_or(PhpValue::Null);
        let hash = ports.passwords.hash(&plain)?;
        set(&mut userdata, "user_pass", hash);
        action(
            read,
            "wp_set_password",
            vec![hv(&plain), HookValue::Int(user_id), user_obj.clone()],
        )?;
        send_password = filter(
            read,
            "send_password_change_email",
            HookValue::Bool(true),
            vec![hv(&user), hv(&PhpValue::Array(userdata.clone()))],
        )?;
        plaintext = Some(plain);
    }
    let given = PhpValue::Array(userdata.clone());
    let mut send_email = HookValue::Bool(false);
    if isset_field(&given, "user_email")
        && !identical(
            &entry(&user, "user_email"),
            field(&given, "user_email").unwrap_or(&PhpValue::Null),
        )
    {
        send_email = filter(
            read,
            "send_email_change_email",
            HookValue::Bool(true),
            vec![hv(&user), hv(&given)],
        )?;
    }
    steps.clean_user_cache(&user_obj)?;

    // L2846-L2848: the merge and the insert.
    let user_items = match &user {
        PhpValue::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let merged = PhpValue::Array(array_merge(user_items, userdata.clone()));
    let user_id = match insert_user(&merged, steps, ports)? {
        Ok(id) => id,
        Err(error) => return Ok(Err(error)),
    };

    // L2850-L2963: the mails.
    let blog_name = to_php_string(
        &read
            .formatting
            .specialchars_decode(&option(ports, "blogname")?)?,
    );
    let (send_password, send_email) = (truthy(&send_password), truthy(&send_email));
    let switched = if send_password || send_email {
        ports.locales.switch_to_user_locale(user_id)?
    } else {
        false
    };
    if send_password {
        change_mail(
            ports,
            "password_change_email",
            PASSWORD_TEXT,
            "[%s] Password Changed",
            &user,
            &merged,
            &blog_name,
            None,
        )?;
    }
    if send_email {
        let new_email = entry(&merged, "user_email");
        change_mail(
            ports,
            "email_change_email",
            EMAIL_TEXT,
            "[%s] Email Changed",
            &user,
            &merged,
            &blog_name,
            Some(&new_email),
        )?;
    }
    if switched {
        ports.locales.restore_previous_locale()?;
    }

    // L2965-L3003: the current user's cookie.
    let current = ports.current.current()?;
    let current_id = pv(&current).and_then(|c| match c {
        PhpValue::Object { properties, .. } => properties
            .into_iter()
            .find(|(k, _)| *k == key("ID"))
            .map(|(_, v)| v),
        _ => None,
    });
    if current_id == Some(PhpValue::Int(user_id)) && plaintext.is_some() {
        let cookie = ports.cookies.logged_in_cookie()?;
        let life = filter(
            read,
            "auth_cookie_expiration",
            HookValue::Int(DEFAULT_COOKIE_LIFE),
            vec![HookValue::Int(user_id), HookValue::Bool(false)],
        )?;
        let life = pv(&life).map_or(0, |v| to_php_int(&v));
        ports.cookies.clear()?;
        let is_cookie = !matches!(cookie, PhpValue::Bool(false));
        let token = if is_cookie {
            entry(&cookie, "token")
        } else {
            text(b"")
        };
        let remember = is_cookie && to_php_int(&entry(&cookie, "expiration")) - now(read)? > life;
        ports.cookies.set(user_id, remember, &token)?;
    }
    action(
        read,
        "wp_update_user",
        vec![HookValue::Int(user_id), hv(&merged), hv(&userdata_raw)],
    )?;
    Ok(Ok(user_id))
}

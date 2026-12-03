//! `wp_insert_user( $userdata )` (user.php L2300-L2745), in RC2's order (Composed Method).

use speedyspec_php_serialize::semantics::{array_merge, is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_users_contracts::{UserChanges, UserError, UserId, UserWriteResult};

use super::{
    UserWriteSteps, UserWritingPorts, action, empty_field, field, filter, filter_value, gmdate,
    isset_field, key, mb_len, mb_prefix, now, option, text, username_exists, wp_error, wp_slash,
    wp_unslash,
};
use crate::php::{hv, pv, truthy};

/// `E_USER_WARNING`.
const E_USER_WARNING: i64 = 512;

/// The empty-password warning (user.php L2342-L2346).
const EMPTY_PASSWORD: &str = "The user_pass field is required when creating a new user. The user will need to reset \
their password before logging in.";

/// A value as PHP's `(string)` gives it.
fn bytes(value: &PhpValue) -> Vec<u8> {
    to_php_string(value)
}

/// `$value ?: ''` for `empty( $userdata[ $name ] ) ? '' : $userdata[ $name ]`.
fn or_empty(userdata: &PhpValue, name: &str) -> PhpValue {
    if empty_field(userdata, name) {
        text(b"")
    } else {
        field(userdata, name).cloned().unwrap_or(PhpValue::Null)
    }
}

/// `empty( $userdata[ $name ] ) ? $default : $userdata[ $name ]`.
fn or_default(userdata: &PhpValue, name: &str, default: &[u8]) -> PhpValue {
    if empty_field(userdata, name) {
        text(default)
    } else {
        field(userdata, name).cloned().unwrap_or(PhpValue::Null)
    }
}

/// PHP's `===` between two plain values.
pub(crate) fn identical(a: &PhpValue, b: &PhpValue) -> bool {
    match (a, b) {
        (PhpValue::Float(x), PhpValue::Float(y)) => x == y,
        _ => a == b,
    }
}

/// `strcasecmp( $a, $b ) === 0`: equal after ASCII lowercasing.
fn strcaseeq(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The id `$userdata['ID']` names when it isn't empty.
fn update_id(userdata: &PhpValue) -> Option<i64> {
    (!empty_field(userdata, "ID"))
        .then(|| to_php_int(field(userdata, "ID").unwrap_or(&PhpValue::Null)))
}

/// `strtolower()` on bytes, as PHP 8's locale-insensitive one.
fn lower(value: &[u8]) -> Vec<u8> {
    value.to_ascii_lowercase()
}

/// `in_array( strtolower( $login ), array_map( 'strtolower', (array) $illegal ), true )`.
fn is_illegal(login: &[u8], illegal: &PhpValue) -> bool {
    let list = match illegal {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        PhpValue::Null => Vec::new(),
        other => vec![other.clone()],
    };
    let login = lower(login);
    list.iter().any(|v| match v {
        PhpValue::Array(_) | PhpValue::Object { .. } | PhpValue::Custom { .. } => false,
        scalar => lower(&bytes(scalar)) == login,
    })
}

/// The meta writes: `add_user_meta()` on insert, `update_user_meta()` on update.
fn write_meta(
    ports: &UserWritingPorts,
    user_id: i64,
    meta: &[(PhpKey, PhpValue)],
    update: bool,
) -> Result<(), UserError> {
    let user = MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))?;
    for (name, value) in meta {
        let name = match name {
            PhpKey::Str(b) => b.clone(),
            PhpKey::Int(n) => n.to_string().into_bytes(),
        };
        let meta_key = MetaKey::new(name);
        let object = ObjectId(user_id.max(0) as u64);
        let result = if update {
            ports
                .read
                .meta
                .update(&user, object, &meta_key, value.clone(), None)
                .map(|_| ())
        } else {
            ports
                .read
                .meta
                .add(&user, object, &meta_key, value.clone(), false)
                .map(|_| ())
        };
        result.map_err(|e| UserError::Hook(e.to_string()))?;
    }
    Ok(())
}

/// `wp_insert_user( $userdata )`, given the array after RC2's object conversion: the user's id, or the `WP_Error`.
/// A password hash that can't be made answers `Err` with nothing written.
pub fn insert_user(
    userdata: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<UserWriteResult, UserError> {
    let read = &ports.read;
    let mut userdata = match userdata {
        PhpValue::Array(_) => userdata.clone(),
        other => PhpValue::Array(speedyspec_php_serialize::semantics::to_array(other.clone())),
    };
    let ud = |name: &str| field(&userdata, name).cloned();

    // L2300-L2336: insert or update, and the password.
    let (update, mut user_id, old_user, user_pass) = match update_id(&userdata) {
        Some(id) => {
            let Some(old) = steps.user_data(id)? else {
                return Ok(Err(wp_error(read, "invalid_user_id", "Invalid user ID.")?));
            };
            let email = steps.prop(&old, "user_email")?;
            steps.set_prop(&old, "user_email", &wp_slash(&email))?;
            let pass = if empty_field(&userdata, "user_pass") {
                steps.prop(&old, "user_pass")?
            } else {
                ud("user_pass").unwrap_or(PhpValue::Null)
            };
            (true, id, Some(old), pass)
        }
        None => {
            if empty_field(&userdata, "user_pass") {
                let message = read.translator.translate(EMPTY_PASSWORD, None)?;
                read.notices
                    .trigger_error("wp_insert_user", &message, E_USER_WARNING)?;
                speedyspec_php_serialize::semantics::set(
                    match &mut userdata {
                        PhpValue::Array(items) => items,
                        _ => unreachable!("userdata is an array"),
                    },
                    "user_pass",
                    text(b""),
                );
            }
            let plain = field(&userdata, "user_pass")
                .cloned()
                .unwrap_or(PhpValue::Null);
            (false, 0, None, ports.passwords.hash(&plain)?)
        }
    };
    let ud = |name: &str| field(&userdata, name).cloned();
    let old_prop = |name: &str| -> Result<PhpValue, UserError> {
        match &old_user {
            Some(old) => steps.prop(old, name),
            None => Ok(PhpValue::Null),
        }
    };

    // L2338-L2375: the login.
    let login_raw = ud("user_login").unwrap_or(text(b""));
    let sanitized = read.formatting.sanitize_user(&login_raw, true)?;
    let pre_login = filter_value(read, "pre_user_login", &sanitized, vec![])?;
    let user_login = crate::php::trim(&pre_login)?;
    if user_login.is_empty() || user_login == b"0" {
        return Ok(Err(wp_error(
            read,
            "empty_user_login",
            "Cannot create a user with an empty login name.",
        )?));
    } else if mb_len(&user_login) > 60 {
        return Ok(Err(wp_error(
            read,
            "user_login_too_long",
            "Username may not be longer than 60 characters.",
        )?));
    }
    if !update && truthy(&username_exists(&text(&user_login), steps, ports)?) {
        return Ok(Err(wp_error(
            read,
            "existing_user_login",
            "Sorry, that username already exists!",
        )?));
    }
    let illegal = filter_value(
        read,
        "illegal_user_logins",
        &PhpValue::Array(Vec::new()),
        vec![],
    )?;
    if is_illegal(&user_login, &illegal) {
        return Ok(Err(wp_error(
            read,
            "invalid_username",
            "Sorry, that username is not allowed.",
        )?));
    }

    // L2377-L2418: the nicename, made unique.
    let nicename = if empty_field(&userdata, "user_nicename") {
        text(mb_prefix(&user_login, 50))
    } else {
        read.formatting
            .sanitize_user(&ud("user_nicename").unwrap_or(PhpValue::Null), true)?
    };
    let nicename = read.formatting.sanitize_title(&nicename)?;
    let mut user_nicename = filter_value(read, "pre_user_nicename", &nicename, vec![])?;
    if is_empty(&user_nicename) {
        return Ok(Err(wp_error(
            read,
            "empty_user_nicename",
            "Cannot create a user with an empty nicename.",
        )?));
    } else if mb_len(&bytes(&user_nicename)) > 50 {
        return Ok(Err(wp_error(
            read,
            "user_nicename_too_long",
            "Nicename may not be longer than 50 characters.",
        )?));
    }
    let base = bytes(&user_nicename);
    if read.users.nicename_owner(&base, &user_login)?.is_some() {
        let mut suffix = 2usize;
        loop {
            let suffix_text = suffix.to_string();
            let base_length = 49usize.saturating_sub(mb_len(suffix_text.as_bytes()));
            let mut alt = mb_prefix(&base, base_length).to_vec();
            alt.extend_from_slice(format!("-{suffix}").as_bytes());
            suffix += 1;
            if read.users.nicename_owner(&alt, &user_login)?.is_none() {
                user_nicename = text(&alt);
                break;
            }
        }
    }

    // L2420-L2468: the email, the URL, the registration date, the key and spam.
    let raw_email = or_empty(&userdata, "user_email");
    let user_email = filter_value(read, "pre_user_email", &raw_email, vec![])?;
    let email_changed =
        !update || !strcaseeq(&bytes(&user_email), &bytes(&old_prop("user_email")?));
    if email_changed
        && !ports.constants.is_defined("WP_IMPORTING")?
        && truthy(&super::email_exists(&user_email, steps, ports)?)
    {
        return Ok(Err(wp_error(
            read,
            "existing_user_email",
            "Sorry, that email address is already used!",
        )?));
    }
    let raw_url = or_empty(&userdata, "user_url");
    let user_url = filter_value(read, "pre_user_url", &raw_url, vec![])?;
    if mb_len(&bytes(&user_url)) > 100 {
        return Ok(Err(wp_error(
            read,
            "user_url_too_long",
            "User URL may not be longer than 100 characters.",
        )?));
    }
    let user_registered = if empty_field(&userdata, "user_registered") {
        text(gmdate(now(read)?).as_bytes())
    } else {
        ud("user_registered").unwrap_or(PhpValue::Null)
    };
    let user_activation_key = or_empty(&userdata, "user_activation_key");
    let multisite = read.sites.is_multisite()?;
    if !empty_field(&userdata, "spam") && !multisite {
        return Ok(Err(wp_error(
            read,
            "no_spam",
            "Sorry, marking a user as spam is only supported on Multisite.",
        )?));
    }
    let spam = if empty_field(&userdata, "spam") {
        PhpValue::Int(0)
    } else {
        PhpValue::Bool(true)
    };

    // L2470-L2578: the meta and the display name.
    let mut meta: Vec<(PhpKey, PhpValue)> = Vec::new();
    let nickname = if empty_field(&userdata, "nickname") {
        text(&user_login)
    } else {
        ud("nickname").unwrap_or(PhpValue::Null)
    };
    meta.push((
        key("nickname"),
        filter_value(read, "pre_user_nickname", &nickname, vec![])?,
    ));
    let first_name = or_empty(&userdata, "first_name");
    let first_name = filter_value(read, "pre_user_first_name", &first_name, vec![])?;
    meta.push((key("first_name"), first_name.clone()));
    let last_name = or_empty(&userdata, "last_name");
    let last_name = filter_value(read, "pre_user_last_name", &last_name, vec![])?;
    meta.push((key("last_name"), last_name.clone()));
    let display_name = if empty_field(&userdata, "display_name") {
        if update {
            text(&user_login)
        } else if !is_empty(&first_name) && !is_empty(&last_name) {
            let format = read.translator.translate(
                "%1$s %2$s",
                Some("Display name based on first name and last name"),
            )?;
            let mut out = format.into_bytes();
            out = replace(&out, b"%1$s", &bytes(&first_name));
            out = replace(&out, b"%2$s", &bytes(&last_name));
            text(&out)
        } else if !is_empty(&first_name) {
            first_name.clone()
        } else if !is_empty(&last_name) {
            last_name.clone()
        } else {
            text(&user_login)
        }
    } else {
        ud("display_name").unwrap_or(PhpValue::Null)
    };
    let display_name = filter_value(read, "pre_user_display_name", &display_name, vec![])?;
    let description = or_empty(&userdata, "description");
    meta.push((
        key("description"),
        filter_value(read, "pre_user_description", &description, vec![])?,
    ));
    meta.push((
        key("rich_editing"),
        or_default(&userdata, "rich_editing", b"true"),
    ));
    meta.push((
        key("syntax_highlighting"),
        or_default(&userdata, "syntax_highlighting", b"true"),
    ));
    meta.push((
        key("infinite_scrolling"),
        or_default(&userdata, "infinite_scrolling", b"true"),
    ));
    let shortcuts_off = empty_field(&userdata, "comment_shortcuts")
        || ud("comment_shortcuts").is_some_and(|v| v == text(b"false"));
    meta.push((
        key("comment_shortcuts"),
        text(if shortcuts_off { b"false" } else { b"true" }),
    ));
    let admin_color = bytes(&or_default(&userdata, "admin_color", b"modern"));
    let admin_color: Vec<u8> = admin_color
        .into_iter()
        .filter(|b| b.is_ascii_alphanumeric() || b" _.-@".contains(b))
        .collect();
    meta.push((key("admin_color"), text(&admin_color)));
    meta.push((
        key("use_ssl"),
        text(if empty_field(&userdata, "use_ssl") {
            b"0"
        } else {
            b"1"
        }),
    ));
    meta.push((
        key("show_admin_bar_front"),
        or_default(&userdata, "show_admin_bar_front", b"true"),
    ));
    let locale = if isset_field(&userdata, "locale") {
        ud("locale").unwrap_or(PhpValue::Null)
    } else {
        text(b"")
    };
    meta.push((key("locale"), locale));

    // L2580-L2630: the row, filtered.
    let compacted = PhpValue::Array(vec![
        (key("user_pass"), user_pass.clone()),
        (key("user_nicename"), user_nicename),
        (key("user_email"), user_email.clone()),
        (key("user_url"), user_url),
        (key("user_registered"), user_registered),
        (key("user_activation_key"), user_activation_key),
        (key("display_name"), display_name),
    ]);
    let mut data = match wp_unslash(&compacted) {
        PhpValue::Array(items) => items,
        _ => Vec::new(),
    };
    if !update {
        data.push((key("user_login"), text(&user_login)));
    }
    if multisite {
        data.push((key("spam"), spam));
    }
    let data = filter(
        read,
        "wp_pre_insert_user_data",
        hv(&PhpValue::Array(data)),
        vec![
            HookValue::Bool(update),
            if update {
                HookValue::Int(user_id)
            } else {
                HookValue::Null
            },
            hv(&userdata),
        ],
    )?;
    let data = pv(&data).unwrap_or(PhpValue::Null);
    let changes = match UserChanges::from_php(&data) {
        Some(changes) if !changes.0.is_empty() => changes,
        _ => {
            return Ok(Err(wp_error(
                read,
                "empty_data",
                "Not enough data to create this user.",
            )?));
        }
    };

    // L2632-L2670: the write.
    if update {
        let mut changes = changes;
        if !identical(&user_email, &old_prop("user_email")?)
            || !identical(&user_pass, &old_prop("user_pass")?)
        {
            match changes
                .0
                .iter_mut()
                .find(|(c, _)| c == b"user_activation_key")
            {
                Some(slot) => slot.1 = text(b""),
                None => changes.0.push((b"user_activation_key".to_vec(), text(b""))),
            }
        }
        read.users.update(UserId(user_id), &changes)?;
    } else {
        user_id = read.users.insert(&changes)?.0;
    }
    let user = steps.new_user(user_id)?;
    if !update {
        action(
            read,
            "wp_set_password",
            vec![
                hv(&ud("user_pass").unwrap_or(PhpValue::Null)),
                HookValue::Int(user_id),
                user.clone(),
            ],
        )?;
    }

    // L2672-L2694: the meta, the contact methods and the role.
    let update_flag = HookValue::Bool(update);
    let meta = filter(
        read,
        "insert_user_meta",
        hv(&PhpValue::Array(meta)),
        vec![user.clone(), update_flag.clone(), hv(&userdata)],
    )?;
    let custom = match ud("meta_input") {
        Some(PhpValue::Array(items)) if !items.is_empty() => PhpValue::Array(items),
        _ => PhpValue::Array(Vec::new()),
    };
    let custom = filter(
        read,
        "insert_custom_user_meta",
        hv(&custom),
        vec![user.clone(), update_flag, hv(&userdata)],
    )?;
    let as_items = |value: &HookValue| match pv(value) {
        Some(PhpValue::Array(items)) => items,
        _ => Vec::new(),
    };
    let meta = array_merge(as_items(&meta), as_items(&custom));
    write_meta(ports, user_id, &meta, update)?;
    if let PhpValue::Array(methods) = steps.contact_methods(&user)? {
        for (name, _) in methods {
            let name = speedyspec_php_serialize::semantics::key_to_string(&name);
            if isset_field(&userdata, &name) {
                let value = ud(&name).unwrap_or(PhpValue::Null);
                write_meta(ports, user_id, &[(key(&name), value)], true)?;
            }
        }
    }
    if isset_field(&userdata, "role") {
        steps.set_role(&user, &ud("role").unwrap_or(PhpValue::Null))?;
    } else if !update {
        steps.set_role(&user, &option(ports, "default_role")?)?;
    }

    // L2696-L2745: the caches, then the hooks.
    steps.clean_user_cache(&HookValue::Int(user_id))?;
    if let (true, Some(old)) = (update, &old_user) {
        action(
            read,
            "profile_update",
            vec![HookValue::Int(user_id), old.clone(), hv(&userdata)],
        )?;
        if let Some(spam) = ud("spam").filter(|v| !matches!(v, PhpValue::Null))
            && !identical(&spam, &steps.prop(old, "spam")?)
        {
            let hook = if spam == text(b"1") {
                "make_spam_user"
            } else {
                "make_ham_user"
            };
            action(read, hook, vec![HookValue::Int(user_id)])?;
        }
    } else {
        action(
            read,
            "user_register",
            vec![HookValue::Int(user_id), hv(&userdata)],
        )?;
    }
    Ok(Ok(user_id))
}

/// `str_replace( $from, $to, $subject )` on bytes.
pub(crate) fn replace(subject: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return subject.to_vec();
    }
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(from) {
            out.extend_from_slice(to);
            i += from.len();
        } else {
            out.push(subject[i]);
            i += 1;
        }
    }
    out
}

//! The write ports' defaults: the PHP adapters to code the users port doesn't own (pluggable.php's passwords, mail,
//! auth cookies and new-user notification, wp-admin's links, post.php's posts, l10n.php's locales, the URLs,
//! `WP_Error`, the request's superglobals, `wp_admin_notice()` and `register_meta()`), and [`Resolved`] for each
//! write port, the write surface and `wp_set_password()`'s port.
//!
//! Each PHP adapter calls WordPress's function when it is declared and gives the contracts' neutral answer otherwise;
//! the password adapter fails closed, so a write never stores a plaintext or empty hash.

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::{
    AdminNotices, AuthCookieRefresh, ErrorObjects, Links, Locales, Mailer, MetaRegistration,
    NewUserNotification, PasswordSetter, Passwords, RequestValues, Urls, UserError,
    UserPostTypeFacts, UserPosts, UserWriteResult, UserWrites,
};

use crate::adapters::{
    Resolved, call_helper, call_method, call_php, exists, field, not_parked, php_value, rust_value,
    truthy,
};

fn word(text: &str) -> Value {
    Value::Str(text.into())
}

/// A hook value as PHP holds it: an object the rules carry as a live marker (a filter's answer read through the
/// codec) is the very object again.
pub(crate) fn live(value: &HookValue) -> Result<Value, UserError> {
    php_value(&rust_value(value)?)
}

/// `function( ...$args )` when it is declared, else `neutral`.
fn call_or(function: &str, args: &[Value], neutral: Value) -> Result<Value, UserError> {
    not_parked()?;
    if !exists(function) {
        return Ok(neutral);
    }
    call_php(function, args)
}

/// pluggable.php's `wp_hash_password()`, `wp_generate_password()` and `wp_rand()`. Undeclared, each fails: a write
/// stores nothing rather than a plaintext or empty hash.
pub struct PhpPasswords;

impl PhpPasswords {
    fn run(&self, function: &str, args: &[Value]) -> Result<PhpValue, UserError> {
        not_parked()?;
        if !exists(function) {
            return Err(UserError::Thrown {
                class: "Error".into(),
                message: format!("{function}() is not available"),
            });
        }
        rust_value(&call_php(function, args)?)
    }
}

impl Passwords for PhpPasswords {
    fn hash(&self, password: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("wp_hash_password", &[php_value(password)?])
    }

    fn generate(&self, length: i64, special: bool) -> Result<PhpValue, UserError> {
        self.run(
            "wp_generate_password",
            &[Value::Int(length), Value::Bool(special)],
        )
    }

    fn rand(&self) -> Result<PhpValue, UserError> {
        self.run("wp_rand", &[])
    }

    /// pluggable.php's `wp_check_password()` (the password area's, or a plugin's); `false` without it, which fails
    /// closed.
    fn check(
        &self,
        password: &PhpValue,
        hash: &PhpValue,
        user_id: &PhpValue,
    ) -> Result<bool, UserError> {
        Ok(truthy(&call_or(
            "wp_check_password",
            &[php_value(password)?, php_value(hash)?, php_value(user_id)?],
            Value::Bool(false),
        )?))
    }

    /// pluggable.php's `wp_password_needs_rehash()`; `false` without it.
    fn needs_rehash(&self, hash: &PhpValue, user_id: &PhpValue) -> Result<bool, UserError> {
        Ok(truthy(&call_or(
            "wp_password_needs_rehash",
            &[php_value(hash)?, php_value(user_id)?],
            Value::Bool(false),
        )?))
    }
}

/// pluggable.php's `wp_mail()`; `false` when it isn't declared.
pub struct PhpMailer;

impl Mailer for PhpMailer {
    fn mail(
        &self,
        to: &PhpValue,
        subject: &PhpValue,
        message: &PhpValue,
        headers: &PhpValue,
    ) -> Result<HookValue, UserError> {
        call_or(
            "wp_mail",
            &[
                php_value(to)?,
                php_value(subject)?,
                php_value(message)?,
                php_value(headers)?,
            ],
            Value::Bool(false),
        )
    }
}

/// wp-admin/includes/bookmark.php's `wp_delete_link()`; nothing when it isn't declared.
pub struct PhpLinks;

impl Links for PhpLinks {
    fn delete_link(&self, id: &PhpValue) -> Result<(), UserError> {
        call_or("wp_delete_link", &[php_value(id)?], Value::Null).map(|_| ())
    }
}

/// post.php's `get_post_types()`, `post_type_supports()` and `wp_delete_post()`; no types and nothing deleted when
/// they aren't declared.
pub struct PhpUserPosts;

impl UserPosts for PhpUserPosts {
    fn post_types(&self) -> Result<Vec<UserPostTypeFacts>, UserError> {
        not_parked()?;
        if !exists("get_post_types") || !exists("post_type_supports") {
            return Ok(Vec::new());
        }
        Ok(match rust_value(&call_helper("post_type_facts", &[])?)? {
            PhpValue::Array(types) => types
                .into_iter()
                .map(|(_, facts)| UserPostTypeFacts {
                    name: to_php_string(&field(&facts, "name")),
                    delete_with_user: field(&facts, "delete_with_user"),
                    supports_author: !is_empty(&field(&facts, "supports_author")),
                })
                .collect(),
            _ => Vec::new(),
        })
    }

    fn delete_post(&self, id: &PhpValue) -> Result<(), UserError> {
        call_or("wp_delete_post", &[php_value(id)?], Value::Null).map(|_| ())
    }
}

/// l10n.php's locale switching; `false`, nothing and `array()` when it isn't declared.
pub struct PhpLocales;

impl Locales for PhpLocales {
    fn switch_to_user_locale(&self, user_id: i64) -> Result<bool, UserError> {
        Ok(truthy(&call_or(
            "switch_to_user_locale",
            &[Value::Int(user_id)],
            Value::Bool(false),
        )?))
    }

    fn restore_previous_locale(&self) -> Result<(), UserError> {
        call_or("restore_previous_locale", &[], Value::Null).map(|_| ())
    }

    fn available_languages(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or(
            "get_available_languages",
            &[],
            Value::Array(Vec::new()),
        )?)
    }
}

/// link-template.php's `home_url()`, `self_admin_url()`, general-template.php's `wp_login_url()` and functions.php's
/// `wp_nonce_url()`; `''` (and the URL unchanged) when they aren't declared.
pub struct PhpUrls;

impl Urls for PhpUrls {
    fn home_url(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or("home_url", &[], word(""))?)
    }

    fn self_admin_url(&self, path: &[u8]) -> Result<PhpValue, UserError> {
        let path = php_value(&PhpValue::Str(path.to_vec()))?;
        rust_value(&call_or("self_admin_url", &[path], word(""))?)
    }

    fn login_url(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or("wp_login_url", &[], word(""))?)
    }

    fn lostpassword_url(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or("wp_lostpassword_url", &[], word(""))?)
    }

    fn login_url_for(
        &self,
        redirect: &PhpValue,
        force_reauth: bool,
    ) -> Result<PhpValue, UserError> {
        rust_value(&call_or(
            "wp_login_url",
            &[php_value(redirect)?, Value::Bool(force_reauth)],
            word(""),
        )?)
    }

    fn nonce_url(&self, url: &PhpValue, action: &[u8]) -> Result<PhpValue, UserError> {
        let action = php_value(&PhpValue::Str(action.to_vec()))?;
        let answer = call_or("wp_nonce_url", &[php_value(url)?, action], Value::Null)?;
        if matches!(answer, Value::Null) && !exists("wp_nonce_url") {
            return Ok(url.clone());
        }
        rust_value(&answer)
    }
}

/// Live `WP_Error` objects, made and read through PHP.
pub struct PhpErrorObjects;

impl ErrorObjects for PhpErrorObjects {
    fn new_error(&self) -> Result<HookValue, UserError> {
        call_helper("new_error", &[])
    }

    fn add(
        &self,
        error: &HookValue,
        code: &str,
        message: &PhpValue,
        data: &PhpValue,
    ) -> Result<(), UserError> {
        call_method(
            &live(error)?,
            "add",
            &[word(code), php_value(message)?, php_value(data)?],
        )
        .map(|_| ())
    }

    fn has_errors(&self, error: &HookValue) -> Result<bool, UserError> {
        Ok(truthy(&call_method(&live(error)?, "has_errors", &[])?))
    }

    /// `is_wp_error( $value )`; while load.php's function isn't declared, its test alone, `$value instanceof
    /// WP_Error` (PHP's `is_a()`), so a failed sign-in is never taken for a user (review concern 2: fail closed).
    fn is_error(&self, value: &HookValue) -> Result<bool, UserError> {
        not_parked()?;
        let value = live(value)?;
        if exists("is_wp_error") {
            return Ok(truthy(&call_php("is_wp_error", &[value])?));
        }
        Ok(truthy(&call_php(
            "is_a",
            &[value, Value::Str("WP_Error".into())],
        )?))
    }

    fn error_code(&self, error: &HookValue) -> Result<PhpValue, UserError> {
        rust_value(&call_method(&live(error)?, "get_error_code", &[])?)
    }
}

/// The request's `$_POST`, `$_COOKIE` and `$GLOBALS`, read and written live.
pub struct PhpRequestValues;

/// A `array( isset, value )` pair a helper answered.
fn present(pair: Value) -> Result<Option<PhpValue>, UserError> {
    match rust_value(&pair)? {
        PhpValue::Array(items) => match items.as_slice() {
            [(_, PhpValue::Bool(true)), (_, value)] => Ok(Some(value.clone())),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

impl RequestValues for PhpRequestValues {
    fn post(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        present(call_helper("post_value", &[word(key)])?)
    }

    fn set_post(&self, key: &str, value: &PhpValue) -> Result<(), UserError> {
        call_helper("set_post_value", &[word(key), php_value(value)?]).map(|_| ())
    }

    fn cookie(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        present(call_helper("cookie_value", &[word(key)])?)
    }

    fn global(&self, name: &str) -> Result<HookValue, UserError> {
        call_helper("global_get", &[word(name)])
    }

    fn set_global(&self, name: &str, value: &HookValue) -> Result<(), UserError> {
        call_helper("set_global", &[word(name), live(value)?]).map(|_| ())
    }

    fn request(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        present(crate::keys_adapters::request_value(key)?)
    }

    fn server(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        present(call_helper("server_value", &[word(name)])?)
    }

    fn is_ssl(&self) -> Result<bool, UserError> {
        Ok(truthy(&call_or("is_ssl", &[], Value::Bool(false))?))
    }

    fn is_blog_admin(&self) -> Result<bool, UserError> {
        Ok(truthy(&call_or("is_blog_admin", &[], Value::Bool(false))?))
    }

    fn is_network_admin(&self) -> Result<bool, UserError> {
        Ok(truthy(&call_or(
            "is_network_admin",
            &[],
            Value::Bool(false),
        )?))
    }
}

/// wp-admin/includes/misc.php's `wp_admin_notice()`; nothing printed when it isn't declared.
pub struct PhpAdminNotices;

impl AdminNotices for PhpAdminNotices {
    fn admin_notice(&self, message: &PhpValue, args: &PhpValue) -> Result<(), UserError> {
        call_or(
            "wp_admin_notice",
            &[php_value(message)?, php_value(args)?],
            Value::Null,
        )
        .map(|_| ())
    }
}

/// meta.php's `register_meta()`; `false` when it isn't declared.
pub struct PhpMetaRegistration;

impl MetaRegistration for PhpMetaRegistration {
    fn register_meta(
        &self,
        object_type: &str,
        key: &[u8],
        args: &PhpValue,
    ) -> Result<HookValue, UserError> {
        call_or(
            "register_meta",
            &[
                word(object_type),
                php_value(&PhpValue::Str(key.to_vec()))?,
                php_value(args)?,
            ],
            Value::Bool(false),
        )
    }
}

/// pluggable.php's `wp_parse_auth_cookie()`, `wp_clear_auth_cookie()` and `wp_set_auth_cookie()`, still WordPress's
/// until the users port's phase 7; `false`, nothing and nothing when they aren't declared.
pub struct PhpAuthCookieRefresh;

impl AuthCookieRefresh for PhpAuthCookieRefresh {
    fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or(
            "wp_parse_auth_cookie",
            &[word(""), word("logged_in")],
            Value::Bool(false),
        )?)
    }

    fn clear(&self) -> Result<(), UserError> {
        call_or("wp_clear_auth_cookie", &[], Value::Null).map(|_| ())
    }

    fn set(&self, user_id: i64, remember: bool, token: &PhpValue) -> Result<(), UserError> {
        call_or(
            "wp_set_auth_cookie",
            &[
                Value::Int(user_id),
                Value::Bool(remember),
                word(""),
                php_value(token)?,
            ],
            Value::Null,
        )
        .map(|_| ())
    }
}

/// pluggable.php's `wp_new_user_notification( $user_id, null, $notify )`, still WordPress's until the users port's
/// phase 8; nothing when it isn't declared.
pub struct PhpNewUserNotification;

impl NewUserNotification for PhpNewUserNotification {
    fn notify(&self, user_id: &PhpValue, notify: &PhpValue) -> Result<(), UserError> {
        call_or(
            "wp_new_user_notification",
            &[php_value(user_id)?, Value::Null, php_value(notify)?],
            Value::Null,
        )
        .map(|_| ())
    }
}

// ----- Resolved, for each write port.

impl UserWrites for Resolved<dyn UserWrites> {
    fn insert_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        self.port().insert_user(userdata)
    }
    fn update_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        self.port().update_user(userdata)
    }
    fn create_user(
        &self,
        username: &PhpValue,
        password: &PhpValue,
        email: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        self.port().create_user(username, password, email)
    }
    fn delete_user(&self, id: &PhpValue, reassign: &PhpValue) -> Result<bool, UserError> {
        self.port().delete_user(id, reassign)
    }
    fn editable_roles(&self) -> Result<HookValue, UserError> {
        self.port().editable_roles()
    }
    fn username_exists(&self, username: &PhpValue) -> Result<HookValue, UserError> {
        self.port().username_exists(username)
    }
    fn email_exists(&self, email: &PhpValue) -> Result<HookValue, UserError> {
        self.port().email_exists(email)
    }
    fn validate_username(&self, username: &PhpValue) -> Result<HookValue, UserError> {
        self.port().validate_username(username)
    }
    fn register_new_user(
        &self,
        login: &PhpValue,
        email: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.port().register_new_user(login, email)
    }
    fn send_new_user_notifications(
        &self,
        user_id: &PhpValue,
        notify: &PhpValue,
    ) -> Result<(), UserError> {
        self.port().send_new_user_notifications(user_id, notify)
    }
    fn send_confirmation_on_profile_email(
        &self,
        user_id: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.port().send_confirmation_on_profile_email(user_id)
    }
    fn new_user_email_admin_notice(&self) -> Result<(), UserError> {
        self.port().new_user_email_admin_notice()
    }
    fn register_persisted_preferences_meta(&self) -> Result<(), UserError> {
        self.port().register_persisted_preferences_meta()
    }
}

impl PasswordSetter for Resolved<dyn PasswordSetter> {
    fn set_password(&self, password: &PhpValue, user_id: &PhpValue) -> Result<(), UserError> {
        self.port().set_password(password, user_id)
    }
}

impl Passwords for Resolved<dyn Passwords> {
    fn hash(&self, password: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().hash(password)
    }
    fn generate(&self, length: i64, special: bool) -> Result<PhpValue, UserError> {
        self.port().generate(length, special)
    }
    fn rand(&self) -> Result<PhpValue, UserError> {
        self.port().rand()
    }
    fn check(
        &self,
        password: &PhpValue,
        hash: &PhpValue,
        user_id: &PhpValue,
    ) -> Result<bool, UserError> {
        self.port().check(password, hash, user_id)
    }
    fn needs_rehash(&self, hash: &PhpValue, user_id: &PhpValue) -> Result<bool, UserError> {
        self.port().needs_rehash(hash, user_id)
    }
}

impl Mailer for Resolved<dyn Mailer> {
    fn mail(
        &self,
        to: &PhpValue,
        subject: &PhpValue,
        message: &PhpValue,
        headers: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.port().mail(to, subject, message, headers)
    }
}

impl Links for Resolved<dyn Links> {
    fn delete_link(&self, id: &PhpValue) -> Result<(), UserError> {
        self.port().delete_link(id)
    }
}

impl UserPosts for Resolved<dyn UserPosts> {
    fn post_types(&self) -> Result<Vec<UserPostTypeFacts>, UserError> {
        self.port().post_types()
    }
    fn delete_post(&self, id: &PhpValue) -> Result<(), UserError> {
        self.port().delete_post(id)
    }
}

impl Locales for Resolved<dyn Locales> {
    fn switch_to_user_locale(&self, user_id: i64) -> Result<bool, UserError> {
        self.port().switch_to_user_locale(user_id)
    }
    fn restore_previous_locale(&self) -> Result<(), UserError> {
        self.port().restore_previous_locale()
    }
    fn available_languages(&self) -> Result<PhpValue, UserError> {
        self.port().available_languages()
    }
}

impl Urls for Resolved<dyn Urls> {
    fn home_url(&self) -> Result<PhpValue, UserError> {
        self.port().home_url()
    }
    fn self_admin_url(&self, path: &[u8]) -> Result<PhpValue, UserError> {
        self.port().self_admin_url(path)
    }
    fn login_url(&self) -> Result<PhpValue, UserError> {
        self.port().login_url()
    }
    fn nonce_url(&self, url: &PhpValue, action: &[u8]) -> Result<PhpValue, UserError> {
        self.port().nonce_url(url, action)
    }
    fn lostpassword_url(&self) -> Result<PhpValue, UserError> {
        self.port().lostpassword_url()
    }
    fn login_url_for(
        &self,
        redirect: &PhpValue,
        force_reauth: bool,
    ) -> Result<PhpValue, UserError> {
        self.port().login_url_for(redirect, force_reauth)
    }
}

impl ErrorObjects for Resolved<dyn ErrorObjects> {
    fn new_error(&self) -> Result<HookValue, UserError> {
        self.port().new_error()
    }
    fn add(
        &self,
        error: &HookValue,
        code: &str,
        message: &PhpValue,
        data: &PhpValue,
    ) -> Result<(), UserError> {
        self.port().add(error, code, message, data)
    }
    fn has_errors(&self, error: &HookValue) -> Result<bool, UserError> {
        self.port().has_errors(error)
    }
    fn is_error(&self, value: &HookValue) -> Result<bool, UserError> {
        self.port().is_error(value)
    }
    fn error_code(&self, error: &HookValue) -> Result<PhpValue, UserError> {
        self.port().error_code(error)
    }
}

impl RequestValues for Resolved<dyn RequestValues> {
    fn post(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        self.port().post(key)
    }
    fn set_post(&self, key: &str, value: &PhpValue) -> Result<(), UserError> {
        self.port().set_post(key, value)
    }
    fn cookie(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        self.port().cookie(key)
    }
    fn global(&self, name: &str) -> Result<HookValue, UserError> {
        self.port().global(name)
    }
    fn set_global(&self, name: &str, value: &HookValue) -> Result<(), UserError> {
        self.port().set_global(name, value)
    }
    fn request(&self, key: &str) -> Result<Option<PhpValue>, UserError> {
        self.port().request(key)
    }
    fn server(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        self.port().server(name)
    }
    fn is_ssl(&self) -> Result<bool, UserError> {
        self.port().is_ssl()
    }
    fn is_blog_admin(&self) -> Result<bool, UserError> {
        self.port().is_blog_admin()
    }
    fn is_network_admin(&self) -> Result<bool, UserError> {
        self.port().is_network_admin()
    }
}

impl AdminNotices for Resolved<dyn AdminNotices> {
    fn admin_notice(&self, message: &PhpValue, args: &PhpValue) -> Result<(), UserError> {
        self.port().admin_notice(message, args)
    }
}

impl MetaRegistration for Resolved<dyn MetaRegistration> {
    fn register_meta(
        &self,
        object_type: &str,
        key: &[u8],
        args: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.port().register_meta(object_type, key, args)
    }
}

impl AuthCookieRefresh for Resolved<dyn AuthCookieRefresh> {
    fn logged_in_cookie(&self) -> Result<PhpValue, UserError> {
        self.port().logged_in_cookie()
    }
    fn clear(&self) -> Result<(), UserError> {
        self.port().clear()
    }
    fn set(&self, user_id: i64, remember: bool, token: &PhpValue) -> Result<(), UserError> {
        self.port().set(user_id, remember, token)
    }
}

impl NewUserNotification for Resolved<dyn NewUserNotification> {
    fn notify(&self, user_id: &PhpValue, notify: &PhpValue) -> Result<(), UserError> {
        self.port().notify(user_id, notify)
    }
}

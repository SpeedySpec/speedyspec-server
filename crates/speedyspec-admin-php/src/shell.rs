//! The admin shell's PHP edge: [`PhpShellHelpers`] (the WordPress helpers with no Rust port yet), [`PhpShellHooks`]
//! (WordPress's hooks), [`PhpResponseCookies`] (`Set-Cookie` through PHP's `header()`, one line each, never replacing
//! another), [`PhpOptions`] (the options through `get_option()` and friends, for a worker without a database) and
//! the `rest_endpoints` callback that keeps every `ss-admin-api/v1` route out of `/batch/v1`.

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_contracts::NAMESPACE;
use speedyspec_admin_shell::{ResponseCookies, ShellHelpers, ShellHooks};
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_operation_contracts::Value;
use speedyspec_php::native::NativeError;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_users_contracts::UserId;

use crate::convert::{from_php, to_php};
use crate::hosting::AdminHosting;
use crate::php_array::{key_of_str, key_text};
use crate::wp::{call, constant, text_of, truthy};

/// The `rest_endpoints` callback.
pub(crate) const NO_BATCH_FILTER: &str = "_ss_admin_no_batch";

/// `name( args… )` as text; empty when it fails.
fn text(name: &str, args: &[Php]) -> String {
    call(name, args).map(|v| text_of(&v)).unwrap_or_default()
}

/// `name( args… )` is truthy; false when it fails.
fn yes(name: &str, args: &[Php]) -> bool {
    call(name, args).is_ok_and(|v| truthy(&v))
}

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// The WordPress helpers the shell calls, in PHP.
pub struct PhpShellHelpers {
    hosting: AdminHosting,
}

impl PhpShellHelpers {
    /// Helpers telling the admin's origins apart by `hosting`'s allow list.
    pub fn new(hosting: AdminHosting) -> Self {
        PhpShellHelpers { hosting }
    }
}

impl RedirectHelpers for PhpShellHelpers {
    fn admin_url(&self) -> String {
        text("admin_url", &[])
    }

    fn validate_redirect(&self, url: &str) -> String {
        text("wp_validate_redirect", &[s(url), s("")])
    }
}

impl ShellHelpers for PhpShellHelpers {
    fn translate(&self, text: &str) -> String {
        crate::wp::translate(text).unwrap_or_else(|_| text.to_owned())
    }

    fn strip_tags(&self, html: &str) -> String {
        text("wp_strip_all_tags", &[s(html)])
    }

    fn home_url(&self, path: &str) -> String {
        text("home_url", &[s(path)])
    }

    fn is_rtl(&self) -> bool {
        yes("is_rtl", &[])
    }

    fn timezone_string(&self) -> String {
        text("wp_timezone_string", &[])
    }

    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String {
        text("add_query_arg", &[s(key), s(value), s(url)])
    }

    fn remove_query_args(&self, keys: &[&str], url: &str) -> String {
        let keys = crate::php_array::list(keys.iter().map(|k| s(k)).collect());
        text("remove_query_arg", &[keys, s(url)])
    }

    fn kses_post(&self, html: &str) -> String {
        text("wp_kses_post", &[s(html)])
    }

    fn kses(&self, html: &str, allowed: &[(&str, &[&str])]) -> String {
        let allowed = Php::Array(
            allowed
                .iter()
                .map(|(element, attributes)| {
                    let attributes = attributes
                        .iter()
                        .map(|a| (key_of_str(a), Php::Bool(true)))
                        .collect();
                    (key_of_str(element), Php::Array(attributes))
                })
                .collect(),
        );
        text("wp_kses", &[s(html), allowed])
    }

    fn cookie_hash(&self) -> String {
        constant("COOKIEHASH").unwrap_or_default()
    }

    fn cookie_path(&self) -> String {
        constant("COOKIEPATH").unwrap_or_else(|| "/".to_owned())
    }

    fn is_ssl(&self) -> bool {
        yes("is_ssl", &[])
    }

    fn post_type_meta_caps(&self) -> Vec<String> {
        match speedyspec_php::eval(
            "speedyspec://admin/shell",
            "return array_map( 'strval', array_keys( (array) ( $GLOBALS['post_type_meta_caps'] ?? array() ) ) );",
        ) {
            Ok(Php::Array(items)) => items.iter().map(|(_, v)| text_of(v)).collect(),
            _ => Vec::new(),
        }
    }

    fn html_entity_decode(&self, html: &str) -> String {
        // ENT_QUOTES, as the reference decodes a failure's message.
        text("html_entity_decode", &[s(html), Php::Int(3), s("UTF-8")])
    }

    fn admin_url_to(&self, path: &str) -> String {
        text("admin_url", &[s(path)])
    }

    fn user_admin_url(&self) -> String {
        text("user_admin_url", &[])
    }

    fn dashboard_url(&self, user: UserId) -> String {
        text("get_dashboard_url", &[Php::Int(user.0)])
    }

    fn has_active_blog(&self, user: UserId) -> bool {
        yes("get_active_blog_for_user", &[Php::Int(user.0)])
    }

    fn is_allowed_http_origin(&self, origin: &str) -> bool {
        yes("is_allowed_http_origin", &[s(origin)])
    }

    fn is_admin_origin(&self, origin: &str) -> bool {
        self.hosting.allows(origin)
    }

    fn request_cookie(&self, name: &str) -> Option<String> {
        let Ok(Php::Array(cookies)) =
            speedyspec_php::eval("speedyspec://admin/shell", "return $_COOKIE;")
        else {
            return None;
        };
        cookies
            .iter()
            .find(|(k, _)| key_text(k) == name)
            .and_then(|(_, v)| match &*v.read() {
                Php::Str(value) => Some(value.clone()),
                _ => None,
            })
    }

    fn set_current_user(&self, user: UserId) {
        let _ = call("wp_set_current_user", &[Php::Int(user.0)]);
    }

    fn authenticated_app_password(&self) -> Option<String> {
        if !yes(
            "function_exists",
            &[s("rest_get_authenticated_app_password")],
        ) {
            return None;
        }
        match call("rest_get_authenticated_app_password", &[])
            .ok()?
            .read()
            .into_owned()
        {
            Php::Str(uuid) if !uuid.is_empty() => Some(uuid),
            _ => None,
        }
    }

    fn admin_email_verification(&self, redirect_to: &str) -> Value {
        if !yes("function_exists", &[s("wp_admin_admin_email_verification")]) {
            return Value::Null;
        }
        call("wp_admin_admin_email_verification", &[s(redirect_to)])
            .map(|v| from_php(&v))
            .unwrap_or(Value::Null)
    }

    fn now(&self) -> i64 {
        crate::wp::php_int(&call("time", &[]).unwrap_or(Php::Int(0)))
    }
}

/// WordPress's hooks, in PHP.
pub struct PhpShellHooks;

impl PhpShellHooks {
    fn fire(function: &str, hook: &str, args: &[Value], extra: Option<Php>) -> Value {
        let mut all = vec![s(hook)];
        all.extend(args.iter().map(to_php));
        all.extend(extra);
        match call(function, &all) {
            Ok(value) => from_php(&value),
            Err(_) => args.first().cloned().unwrap_or(Value::Null),
        }
    }
}

impl ShellHooks for PhpShellHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Value {
        Self::fire("apply_filters", hook, args, None)
    }

    fn do_action(&self, hook: &str, args: &[Value]) {
        Self::fire("do_action", hook, args, None);
    }

    fn apply_filters_with_user(&self, hook: &str, args: &[Value], user: UserId) -> Value {
        let user = call("get_userdata", &[Php::Int(user.0)]).unwrap_or(Php::Bool(false));
        Self::fire("apply_filters", hook, args, Some(user))
    }
}

/// `Set-Cookie` through PHP: `header( 'Set-Cookie: …', false )`, so several cookies are all sent.
pub struct PhpResponseCookies;

impl ResponseCookies for PhpResponseCookies {
    fn set_cookie(&self, set_cookie_line: &str) {
        // A line with a CR or LF would be another header: never sent.
        if set_cookie_line.contains(['\r', '\n']) {
            return;
        }
        let _ = call(
            "header",
            &[
                s(&format!("Set-Cookie: {set_cookie_line}")),
                Php::Bool(false),
            ],
        );
    }
}

/// The options through WordPress's own functions, for a worker without a database (the database's options API
/// replaces it wherever there is one).
pub struct PhpOptions;

/// A PHP exception is kept whole, to be rethrown; anything else failed below PHP.
fn options_error(error: NativeError) -> OptionsError {
    match error {
        NativeError::Rethrow(exception) => OptionsError::Php(exception),
        other => OptionsError::Db(format!("{other:?}")),
    }
}

impl Options for PhpOptions {
    fn get_option(&self, name: &str, default: Option<Php>) -> Result<Php, OptionsError> {
        let mut args = vec![s(name)];
        args.extend(default);
        call("get_option", &args).map_err(options_error)
    }

    fn add_option(
        &self,
        name: &str,
        value: Php,
        deprecated: Php,
        autoload: Php,
    ) -> Result<bool, OptionsError> {
        call("add_option", &[s(name), value, deprecated, autoload])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }

    fn update_option(&self, name: &str, value: Php, autoload: Php) -> Result<bool, OptionsError> {
        call("update_option", &[s(name), value, autoload])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        call("delete_option", &[s(name)])
            .map(|v| truthy(&v))
            .map_err(options_error)
    }
}

/// `_ss_admin_no_batch( $endpoints )`: every route of the `ss-admin-api/v1` namespace without `allow_batch`, on the
/// route and on each of its handlers, so `/batch/v1` refuses them whatever registered them (Task 9's ruling: admin
/// routes are never batchable).
pub(crate) fn no_batch(args: &[Php]) -> Result<Php, NativeError> {
    let endpoints = args.first().cloned().unwrap_or(Php::Null);
    let Php::Array(routes) = endpoints.read().into_owned() else {
        return Ok(endpoints);
    };
    let prefix = format!("/{NAMESPACE}");
    let routes = routes
        .into_iter()
        .map(|(route, handlers)| {
            let path = key_text(&route);
            let admin = path == prefix || path.starts_with(&format!("{prefix}/"));
            let namespaced = matches!(
                &*handlers.read(),
                Php::Array(items) if items.iter().any(|(k, v)| key_text(k) == "namespace" && text_of(v) == NAMESPACE)
            );
            if admin || namespaced {
                (route, without_batch(handlers))
            } else {
                (route, handlers)
            }
        })
        .collect();
    Ok(Php::Array(routes))
}

/// `handlers` (a route's options and its handlers, or one handler) with no `allow_batch` anywhere.
fn without_batch(handlers: Php) -> Php {
    let Php::Array(items) = handlers.read().into_owned() else {
        return handlers;
    };
    Php::Array(
        items
            .into_iter()
            .filter(|(k, _)| *k != Key::Str("allow_batch".into()))
            .map(|(k, v)| match k {
                Key::Int(_) => (k, without_batch(v)),
                _ => (k, v),
            })
            .collect(),
    )
}

/// Adds the `rest_endpoints` callback, last, so nothing after it gives a route `allow_batch` back.
pub(crate) fn request_start() {
    if !yes("function_exists", &[s("add_filter")]) {
        return;
    }
    let _ = call(
        "add_filter",
        &[
            s("rest_endpoints"),
            s(NO_BATCH_FILTER),
            Php::Int(i64::MAX),
            Php::Int(1),
        ],
    );
}

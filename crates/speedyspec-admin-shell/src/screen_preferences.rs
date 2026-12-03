//! `POST ss-admin-api/v1/screen-preferences/{screen}` (operation `ss-admin-api/screen-preferences`): a screen's layout
//! preferences (`WP_REST_Admin_Screen_Preferences_Controller`).
//!
//! The arguments are checked as `WP_REST_Request::has_valid_params()` and `sanitize_params()` check them, then the
//! permission as `update_item_permissions_check()` does: signed in, a screen the registered native pages have takes
//! their capability (`_wp_admin_current_user_can_screen()`, pages without a capability callback first), and the
//! welcome panel needs `edit_theme_options`. Each preference in the request is then written in the reference's order,
//! as the classic Ajax handlers and the Screen Options form write it: user meta through the metadata API (values
//! slashed as `wp_slash()` slashes them, since `update_metadata()` unslashes), the list mode and the Categories box's
//! tab as user settings through the users area. With a `referer`, the answer also says where the list goes next, as
//! `set_screen_options()` redirects.
//!
//! `wp_admin_list_per_page_option()`, `wp_admin_save_screen_option()` (with the `set-screen-option` and
//! `set_screen_option_{$option}` filters) and `wp_admin_set_list_mode()` are ported here.
//!
//! Patterns: Ports and Adapters (user meta through the `Metadata` port, user settings through `UserProfiles`, WordPress's
//! helpers and filters through `ShellHelpers` and `ShellHooks`); Transaction Script (one request, one script, as the
//! reference's `update_item()`).

use indexmap::IndexMap;
use speedyspec_admin::{parse_query, redirect_target};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminReply, PlainRouteHandler,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_users_contracts::{UserId, UserProfiles};

use crate::components::page_capability;
use crate::errors::{
    InvalidParam, checked, error, failed, internal, invalid_param_details, not_logged_in,
};
use crate::native_screen::finish;
use crate::session::{caller, param};
use crate::value::rest_integer;
use crate::{PortsFactory, ShellPorts};

/// Boxes that are always shown: never saved as hidden (see `wp_ajax_closed_postboxes()`).
const ALWAYS_SHOWN: [&str; 4] = ["submitdiv", "linksubmitdiv", "manage-menu", "create-menu"];

/// The handler of `ss-admin-api/screen-preferences`.
pub(crate) struct ScreenPreferences {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for ScreenPreferences {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = update_item(&ports, call);
        checked(&ports, answer)
    }
}

/// The request's arguments, sanitized. A preference given as `null` is present (`has_param()`) with the value PHP's
/// cast of `null` gives (empty, 0, false).
#[derive(Default)]
struct Preferences {
    screen: String,
    referer: String,
    order: Option<Vec<(String, Vec<String>)>>,
    columns: Option<i64>,
    closed: Option<Vec<String>>,
    hidden: Option<Vec<String>>,
    reordering: Option<bool>,
    welcome: Option<bool>,
    per_page: Option<i64>,
    columns_hidden: Option<Vec<String>>,
    mode: Option<String>,
    category_tab: Option<String>,
}

/// `update_item_permissions_check()`, then `update_item()`.
fn update_item(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let request = match arguments(ports, call) {
        Ok(request) => request,
        Err(reply) => return Ok(reply),
    };
    stop_on_failure(ports)?;
    let Some(user) = caller(call) else {
        return Err(not_logged_in(ports));
    };
    let user_id = user.0 as u64;
    // The pages without a capability callback are checked first: a save builds no classic menu.
    if can_screen(ports, &request.screen, user_id) == Some(false) {
        stop_on_failure(ports)?;
        return Err(error(
            "rest_forbidden",
            ports
                .helpers
                .translate("Sorry, you are not allowed to access this page."),
            403,
        ));
    }
    stop_on_failure(ports)?;
    if request.welcome.is_some() && !ports.identity.can(Some(user_id), "edit_theme_options", &[]) {
        return Err(error(
            "rest_cannot_edit_welcome_panel",
            ports
                .helpers
                .translate("Sorry, you are not allowed to change the Welcome panel."),
            403,
        ));
    }
    save(ports, user, &request)
}

/// The writes, in the reference's order, and the answer: the preferences written, as stored.
fn save(ports: &ShellPorts, user: UserId, request: &Preferences) -> Result<AdminReply, AdminError> {
    let meta = UserMeta {
        ports,
        user: ObjectId(user.0 as u64),
    };
    let page = request.screen.as_str();
    let mut saved: IndexMap<String, Value> = IndexMap::new();
    let mut unavailable = Vec::new();

    if let Some(order) = &request.order {
        let order: Vec<(String, String)> = order
            .iter()
            .map(|(context, ids)| (context.clone(), ids.join(",")))
            .collect();
        if !order.is_empty() {
            let stored = PhpValue::Array(
                order
                    .iter()
                    .map(|(context, ids)| (php_key(context), PhpValue::Str(ids.clone().into())))
                    .collect(),
            );
            meta.update(&format!("meta-box-order_{page}"), wp_slash(stored))?;
            saved.insert(
                "order".into(),
                Value::Map(
                    order
                        .iter()
                        .map(|(context, ids)| (context.clone(), values(split(ids))))
                        .collect(),
                ),
            );
        }
    }

    if let Some(columns) = request.columns
        && columns != 0
    {
        meta.update(&format!("screen_layout_{page}"), PhpValue::Int(columns))?;
        saved.insert("columns".into(), Value::Int(columns));
    }

    if let Some(closed) = &request.closed {
        let closed = split(&closed.join(","));
        meta.update(&format!("closedpostboxes_{page}"), wp_slash(keyed(&closed)))?;
        saved.insert("closed".into(), values(closed));
    }

    if let Some(hidden) = &request.hidden {
        let hidden: Vec<(i64, String)> = split(&hidden.join(","))
            .into_iter()
            .filter(|(_, id)| !ALWAYS_SHOWN.contains(&id.as_str()))
            .collect();
        meta.update(&format!("metaboxhidden_{page}"), wp_slash(keyed(&hidden)))?;
        saved.insert("hidden".into(), values(hidden));
    }

    if let Some(enabled) = request.reordering {
        let key = ports.helpers.user_option_name("meta_box_reordering");
        stop_on_failure(ports)?;
        let value = if enabled { "enabled" } else { "disabled" };
        meta.update(&key, PhpValue::Str(value.into()))?;
        saved.insert("reordering".into(), Value::Bool(enabled));
    }

    if let Some(visible) = request.welcome {
        meta.update("show_welcome_panel", PhpValue::Int(i64::from(visible)))?;
        saved.insert("welcome".into(), Value::Bool(visible));
    }

    if let Some(per_page) = request.per_page {
        let option = list_per_page_option(ports, page);
        stop_on_failure(ports)?;
        // As the Screen Options form posts it: a string.
        if save_screen_option(ports, &meta, &option, &per_page.to_string())? {
            let stored = meta.get(&option)?;
            saved.insert("perPage".into(), Value::Int(php_int(&stored)));
        }
    }

    if let Some(columns_hidden) = &request.columns_hidden {
        // As wp_ajax_hidden_columns(): the posted comma-separated list, split, empty for none.
        let list = columns_hidden.join(",");
        let hidden: Vec<String> = if list.is_empty() || list == "0" {
            Vec::new()
        } else {
            list.split(',').map(str::to_owned).collect()
        };
        let stored = PhpValue::Array(
            hidden
                .iter()
                .enumerate()
                .map(|(i, id)| (PhpKey::Int(i as i64), PhpValue::Str(id.clone().into())))
                .collect(),
        );
        meta.update(&format!("manage{page}columnshidden"), wp_slash(stored))?;
        saved.insert(
            "columnsHidden".into(),
            Value::List(hidden.into_iter().map(Value::from).collect()),
        );
    }

    if let Some(mode) = &request.mode {
        match &ports.profiles {
            None => unavailable.push("users"),
            Some(profiles) => {
                if set_list_mode(ports, profiles.as_ref(), user, mode)? {
                    saved.insert("mode".into(), Value::from(mode.as_str()));
                }
            }
        }
    }

    if let Some(tab) = &request.category_tab {
        match &ports.profiles {
            None => {
                if !unavailable.contains(&"users") {
                    unavailable.push("users");
                }
            }
            Some(profiles) => {
                let value = (tab == "pop").then_some("pop");
                if profiles
                    .set_user_setting(user, "cats", value)
                    .map_err(|_| internal(ports))?
                {
                    saved.insert("categoryTab".into(), Value::from(tab.as_str()));
                }
            }
        }
    }

    let referer = referer(ports, &request.referer);
    stop_on_failure(ports)?;
    if !referer.is_empty() {
        // As set_screen_options() redirects after the Screen Options form.
        let mut url = ports
            .helpers
            .remove_query_args(&["pagenum", "apage", "paged"], &referer);
        if let Some(mode) = &request.mode {
            url = ports.helpers.add_query_arg("mode", mode, &url);
        }
        let target = redirect_target(&url, &referer, ports.helpers.as_ref());
        stop_on_failure(ports)?;
        if let Value::Map(target) = target.to_value() {
            saved.extend(target);
        }
    }

    // An empty PHP array is a JSON list.
    let body = if saved.is_empty() && unavailable.is_empty() {
        Value::List(Vec::new())
    } else {
        Value::Map(saved)
    };
    Ok(finish(body, &unavailable))
}

/// The current user's meta, through the metadata API.
struct UserMeta<'a> {
    ports: &'a ShellPorts,
    user: ObjectId,
}

impl UserMeta<'_> {
    fn user_type() -> MetaType {
        MetaType::new("user").expect("the user meta type has a name")
    }

    /// `update_user_meta( $user, $key, $value )`.
    fn update(&self, key: &str, value: PhpValue) -> Result<(), AdminError> {
        self.ports
            .meta
            .update(
                &Self::user_type(),
                self.user,
                &MetaKey::from(key),
                value,
                None,
            )
            .map(|_| ())
            .map_err(|_| internal(self.ports))
    }

    /// `get_user_meta( $user, $key, true )`.
    fn get(&self, key: &str) -> Result<PhpValue, AdminError> {
        self.ports
            .meta
            .get(
                &Self::user_type(),
                self.user,
                Some(&MetaKey::from(key)),
                true,
            )
            .map_err(|_| internal(self.ports))
    }
}

/// The failure a helper met (its filters died or threw): PHP would have stopped there, so nothing after it runs.
fn stop_on_failure(ports: &ShellPorts) -> Result<(), AdminError> {
    match ports.helpers.take_failure() {
        Some(failure) => Err(failed(ports, failure)),
        None => Ok(()),
    }
}

/// `_wp_admin_current_user_can_screen()`: whether one of the registered native pages of `screen` admits `user`, pages
/// without a capability callback first; `None` when no registered page has the screen (it is the user's own).
fn can_screen(ports: &ShellPorts, screen: &str, user: u64) -> Option<bool> {
    let pages: Vec<AdminPage> = ports
        .pages
        .pages()
        .into_iter()
        .filter(|page| {
            let path = page.path.as_str();
            let query = path.split_once('?').map_or("", |(_, query)| query);
            if parse_query(query).iter().any(|(key, _)| key == "page") {
                return false;
            }
            let context = if path.starts_with("network/") {
                AdminContext::Network
            } else if path.starts_with("user/") {
                AdminContext::User
            } else {
                AdminContext::Site
            };
            ports.helpers.page_screen(path, context).screen_id == screen
        })
        .collect();
    if pages.is_empty() {
        return None;
    }
    let (plain, filtered): (Vec<&AdminPage>, Vec<&AdminPage>) = pages
        .iter()
        .partition(|page| page.capability_filter.is_none());
    let admits = plain
        .into_iter()
        .chain(filtered)
        .any(|page| ports.identity.can(Some(user), &page_capability(page), &[]));
    Some(admits)
}

/// `wp_admin_list_per_page_option()`: the user option of a list screen's items per page, as the classic screens name
/// it.
fn list_per_page_option(ports: &ShellPorts, screen: &str) -> String {
    let named = match screen {
        "edit-comments" => Some("edit_comments_per_page"),
        "export-personal-data" => Some("export_personal_data_requests_per_page"),
        "erase-personal-data" => Some("remove_personal_data_requests_per_page"),
        "upload" => Some("upload_per_page"),
        _ => None,
    };
    if let Some(named) = named {
        return named.to_owned();
    }
    if let Some(name) = screen.strip_prefix("edit-") {
        // A post type first, as WP_Screen::get() reads `edit-{$name}`.
        if !name.is_empty()
            && (has(&ports.helpers.post_types(), name) || has(&ports.helpers.taxonomies(), name))
        {
            return format!("edit_{name}_per_page");
        }
    }
    format!("{screen}_per_page").replace('-', "_")
}

fn has(names: &[String], name: &str) -> bool {
    names.iter().any(|n| n == name)
}

/// `wp_admin_save_screen_option( $option, $value )`: core's items per page options as integers from 1 to 999, any
/// other through the `set-screen-option` and `set_screen_option_{$option}` filters; whether it was saved.
fn save_screen_option(
    ports: &ShellPorts,
    meta: &UserMeta<'_>,
    option: &str,
    value: &str,
) -> Result<bool, AdminError> {
    let sanitized = ports.helpers.sanitize_key(option);
    stop_on_failure(ports)?;
    if sanitized != option {
        return Ok(false);
    }
    let mut option = option.to_owned();
    let mut map_option = option.clone();
    let kind = map_option.replace("edit_", "").replace("_per_page", "");
    let taxonomies = ports.helpers.taxonomies();
    stop_on_failure(ports)?;
    if has(&taxonomies, &kind) {
        map_option = "edit_tags_per_page".into();
    } else {
        let post_types = ports.helpers.post_types();
        stop_on_failure(ports)?;
        if has(&post_types, &kind) {
            map_option = "edit_per_page".into();
        } else {
            option = option.replace('-', "_");
        }
    }
    let stored = match map_option.as_str() {
        "edit_per_page"
        | "users_per_page"
        | "edit_comments_per_page"
        | "upload_per_page"
        | "edit_tags_per_page"
        | "plugins_per_page"
        | "export_personal_data_requests_per_page"
        | "remove_personal_data_requests_per_page"
        // Network admin.
        | "sites_network_per_page"
        | "users_network_per_page"
        | "site_users_network_per_page"
        | "plugins_network_per_page"
        | "themes_network_per_page"
        | "site_themes_network_per_page" => {
            let value = php_int(&PhpValue::Str(value.into()));
            if !(1..=999).contains(&value) {
                return Ok(false);
            }
            PhpValue::Int(value)
        }
        _ => {
            let mut screen_option = Value::Bool(false);
            if option.ends_with("_page") || option == "layout_columns" {
                screen_option = ports
                    .hooks
                    .apply_filters(
                        "set-screen-option",
                        &[screen_option, Value::from(option.as_str()), Value::from(value)],
                    )
                    .map_err(|failure| failed(ports, failure))?;
            }
            let filtered = ports
                .hooks
                .apply_filters(
                    &format!("set_screen_option_{option}"),
                    &[screen_option, Value::from(option.as_str()), Value::from(value)],
                )
                .map_err(|failure| failed(ports, failure))?;
            if filtered == Value::Bool(false) {
                return Ok(false);
            }
            php_value(&filtered)
        }
    };
    meta.update(&option, stored)?;
    Ok(true)
}

/// `wp_admin_set_list_mode( $mode )`: the `posts_list_mode` user setting, for `list` or `excerpt` only.
fn set_list_mode(
    ports: &ShellPorts,
    profiles: &dyn UserProfiles,
    user: UserId,
    mode: &str,
) -> Result<bool, AdminError> {
    if !matches!(mode, "list" | "excerpt") {
        return Ok(false);
    }
    profiles
        .set_user_setting(user, "posts_list_mode", Some(mode))
        .map_err(|_| internal(ports))
}

/// A referer as `wp_get_referer()` gives it: a path relative to the admin becomes its URL, and a URL
/// `wp_validate_redirect()` refuses (another host) is none.
fn referer(ports: &ShellPorts, referer: &str) -> String {
    if referer.is_empty() {
        return String::new();
    }
    let referer = if !has_scheme_or_authority(referer) && !referer.starts_with('/') {
        ports.helpers.admin_url_to(referer)
    } else {
        referer.to_owned()
    };
    ports.helpers.validate_redirect(&referer)
}

/// `preg_match( '#^([a-z][a-z0-9+.-]*:)?//#i', $referer )`.
fn has_scheme_or_authority(url: &str) -> bool {
    let rest = match url.find(':') {
        Some(colon) => {
            let scheme = &url[..colon];
            let mut chars = scheme.chars();
            let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
                && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
            if valid && url[colon + 1..].starts_with("//") {
                return true;
            }
            url
        }
        None => url,
    };
    rest.starts_with("//")
}

/// `array_filter( explode( ',', $ids ) )`: the IDs with their keys, empty ones (and `"0"`) left out.
fn split(ids: &str) -> Vec<(i64, String)> {
    ids.split(',')
        .enumerate()
        .filter(|(_, id)| !id.is_empty() && *id != "0")
        .map(|(i, id)| (i as i64, id.to_owned()))
        .collect()
}

/// `array_values( $ids )` as JSON.
fn values(ids: Vec<(i64, String)>) -> Value {
    Value::List(ids.into_iter().map(|(_, id)| Value::from(id)).collect())
}

/// The IDs as the PHP array they are, keys kept.
fn keyed(ids: &[(i64, String)]) -> PhpValue {
    PhpValue::Array(
        ids.iter()
            .map(|(i, id)| (PhpKey::Int(*i), PhpValue::Str(id.clone().into())))
            .collect(),
    )
}

/// A PHP array key: a decimal integer's text is an integer key, as PHP makes it.
fn php_key(key: &str) -> PhpKey {
    match key.parse::<i64>() {
        Ok(i) if i.to_string() == key => PhpKey::Int(i),
        _ => PhpKey::Str(key.as_bytes().to_vec()),
    }
}

/// `wp_slash( $value )`: `addslashes()` on every string, arrays walked.
fn wp_slash(value: PhpValue) -> PhpValue {
    match value {
        PhpValue::Str(bytes) => {
            let mut out = Vec::with_capacity(bytes.len());
            for byte in bytes {
                match byte {
                    b'\'' | b'"' | b'\\' => out.extend([b'\\', byte]),
                    0 => out.extend(b"\\0"),
                    other => out.push(other),
                }
            }
            PhpValue::Str(out)
        }
        PhpValue::Array(items) => {
            PhpValue::Array(items.into_iter().map(|(k, v)| (k, wp_slash(v))).collect())
        }
        other => other,
    }
}

/// A filter's answer as the PHP value `update_user_meta()` stores.
fn php_value(value: &Value) -> PhpValue {
    match value {
        Value::Null => PhpValue::Null,
        Value::Bool(b) => PhpValue::Bool(*b),
        Value::Int(i) => PhpValue::Int(*i),
        Value::Float(f) => PhpValue::Float(*f),
        Value::String(s) => PhpValue::Str(s.clone().into_bytes()),
        Value::Binary(b) => PhpValue::Str(b.clone()),
        Value::DateTime(d) => PhpValue::Str(d.to_string().into_bytes()),
        Value::List(items) => PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (PhpKey::Int(i as i64), php_value(v)))
                .collect(),
        ),
        Value::Map(map) => PhpValue::Array(
            map.iter()
                .map(|(k, v)| (php_key(k), php_value(v)))
                .collect(),
        ),
    }
}

/// `(int) $value`, for a stored value.
fn php_int(value: &PhpValue) -> i64 {
    match value {
        PhpValue::Bool(b) => i64::from(*b),
        PhpValue::Int(i) => *i,
        PhpValue::Float(f) if f.is_finite() => *f as i64,
        PhpValue::Str(s) => {
            crate::value::php_int(&Value::from(String::from_utf8_lossy(s).into_owned()))
        }
        PhpValue::Array(items) => i64::from(!items.is_empty()),
        _ => 0,
    }
}

// ---- The arguments ---------------------------------------------------------------------------------------------

/// What a refused argument answers: its error's code, message and data.
struct Refusal {
    code: &'static str,
    message: String,
    data: Value,
}

/// The arguments as `has_valid_params()` then `sanitize_params()` check them: `screen` through `validate_screen()`
/// and the item schema's through `rest_validate_request_arg()`, all refused ones answered together; then `referer`,
/// which only `sanitize_params()` checks.
fn arguments(ports: &ShellPorts, call: &AdminCall) -> Result<Preferences, AdminReply> {
    let mut refused: Vec<InvalidParam> = Vec::new();
    let mut request = Preferences::default();
    let mut check = |name: &str, result: Result<(), Refusal>| {
        if let Err(refusal) = result {
            refused.push(InvalidParam {
                name: name.to_owned(),
                code: refusal.code.to_owned(),
                message: refusal.message,
                data: refusal.data,
            });
        }
    };

    // The route's own parameter, unless the request overrides it, as get_param() reads them.
    let screen = param(call, "screen").or_else(|| call.path_params.get("screen"));
    check(
        "screen",
        match screen {
            Some(Value::String(s)) if !s.is_empty() && ports.helpers.sanitize_key(s) == *s => {
                request.screen = s.clone();
                Ok(())
            }
            _ => Err(Refusal {
                code: "rest_invalid_screen",
                message: ports.helpers.translate("Invalid screen ID."),
                data: Value::map([("status", Value::Int(400))]),
            }),
        },
    );

    macro_rules! field {
        ($name:literal, $slot:ident, $default:expr, $read:expr) => {
            match param(call, $name) {
                None => {}
                Some(Value::Null) => request.$slot = Some($default),
                Some(value) => check(
                    $name,
                    $read(ports, $name, value).map(|v| request.$slot = Some(v)),
                ),
            }
        };
    }
    field!("order", order, Vec::new(), object_of_lists);
    field!("columns", columns, 0, integer);
    field!("closed", closed, Vec::new(), string_list);
    field!("hidden", hidden, Vec::new(), string_list);
    field!("reordering", reordering, false, boolean);
    field!("welcome", welcome, false, boolean);
    field!("perPage", per_page, 0, integer);
    field!("columnsHidden", columns_hidden, Vec::new(), string_list);
    field!("mode", mode, String::new(), list_mode);
    field!("categoryTab", category_tab, String::new(), category_tab);
    if !refused.is_empty() {
        return Err(invalid_param_details(ports, &refused));
    }
    // `referer` (default ""): no validate callback, so sanitize_params() checks it, once the rest is valid.
    match param(call, "referer") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) => request.referer = s.clone(),
        Some(_) => {
            let refusal = not_of_type(ports, "referer", "string");
            return Err(invalid_param_details(
                ports,
                &[InvalidParam {
                    name: "referer".into(),
                    code: refusal.code.into(),
                    message: refusal.message,
                    data: refusal.data,
                }],
            ));
        }
    }
    Ok(request)
}

/// `rest_invalid_type`: "`param` is not of type `kind`."
fn not_of_type(ports: &ShellPorts, param: &str, kind: &str) -> Refusal {
    Refusal {
        code: "rest_invalid_type",
        message: ports
            .helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", param, 1)
            .replacen("%2$s", kind, 1),
        data: Value::map([("param", Value::from(param))]),
    }
}

/// An `integer` argument (`rest_is_integer()`), as `(int)`.
fn integer(ports: &ShellPorts, name: &str, value: &Value) -> Result<i64, Refusal> {
    rest_integer(value).ok_or_else(|| not_of_type(ports, name, "integer"))
}

/// A `boolean` argument (`rest_is_boolean()`), as `rest_sanitize_boolean()` reads it.
fn boolean(ports: &ShellPorts, name: &str, value: &Value) -> Result<bool, Refusal> {
    let answer = match value {
        Value::Bool(b) => Some(*b),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "false" | "0" => Some(false),
            "true" | "1" => Some(true),
            _ => None,
        },
        _ => None,
    };
    answer.ok_or_else(|| not_of_type(ports, name, "boolean"))
}

/// `mode`: `list` or `excerpt`.
fn list_mode(ports: &ShellPorts, name: &str, value: &Value) -> Result<String, Refusal> {
    one_of(ports, name, value, &["list", "excerpt"])
}

/// `categoryTab`: `all` or `pop`.
fn category_tab(ports: &ShellPorts, name: &str, value: &Value) -> Result<String, Refusal> {
    one_of(ports, name, value, &["all", "pop"])
}

/// A `string` argument with an `enum`.
fn one_of(
    ports: &ShellPorts,
    name: &str,
    value: &Value,
    allowed: &[&str],
) -> Result<String, Refusal> {
    let Value::String(s) = value else {
        return Err(not_of_type(ports, name, "string"));
    };
    if allowed.contains(&s.as_str()) {
        return Ok(s.clone());
    }
    let list = match allowed {
        [one, two] => format!("{one} and {two}"),
        _ => allowed.join(", "),
    };
    Err(Refusal {
        code: "rest_not_in_enum",
        message: ports
            .helpers
            .translate("%1$s is not one of %2$l.")
            .replacen("%1$s", name, 1)
            .replacen("%2$l", &list, 1),
        data: Value::Null,
    })
}

/// An `array` of `string`s: a list (or a map with numeric keys), or a scalar read by `wp_parse_list()`; each item
/// must be a string.
fn string_list(ports: &ShellPorts, name: &str, value: &Value) -> Result<Vec<String>, Refusal> {
    let items: Vec<Value> = match value {
        Value::List(items) => items.clone(),
        Value::Map(map) if map.keys().all(|k| is_numeric(k)) => map.values().cloned().collect(),
        Value::String(s) => parse_list(s),
        Value::Int(i) => parse_list(&i.to_string()),
        Value::Float(f) => parse_list(&f.to_string()),
        Value::Bool(b) => parse_list(if *b { "1" } else { "" }),
        _ => return Err(not_of_type(ports, name, "array")),
    };
    items
        .into_iter()
        .enumerate()
        .map(|(i, item)| match item {
            Value::String(s) => Ok(s),
            _ => Err(not_of_type(ports, &format!("{name}[{i}]"), "string")),
        })
        .collect()
}

/// An `object` whose properties are arrays of strings: a map, a list (its indices as keys) or `""`.
fn object_of_lists(
    ports: &ShellPorts,
    name: &str,
    value: &Value,
) -> Result<Vec<(String, Vec<String>)>, Refusal> {
    let entries: Vec<(String, &Value)> = match value {
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::List(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::String(s) if s.is_empty() => Vec::new(),
        _ => return Err(not_of_type(ports, name, "object")),
    };
    entries
        .into_iter()
        .map(|(key, item)| {
            string_list(ports, &format!("{name}[{key}]"), item).map(|ids| (key, ids))
        })
        .collect()
}

/// `wp_parse_list()` of a string: split at commas and white space, empty parts left out.
fn parse_list(s: &str) -> Vec<Value> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map(Value::from)
        .collect()
}

/// `is_numeric()` of an array key.
fn is_numeric(key: &str) -> bool {
    key.parse::<i64>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_keys_and_drops_empty_ids() {
        assert_eq!(
            split("a,,b,0"),
            vec![(0, "a".to_owned()), (2, "b".to_owned())]
        );
        assert!(split("").is_empty());
    }

    #[test]
    fn slashes_as_wp_slash() {
        assert_eq!(
            wp_slash(PhpValue::Str(b"a'b\"c\\d\0".to_vec())),
            PhpValue::Str(b"a\\'b\\\"c\\\\d\\0".to_vec())
        );
    }

    #[test]
    fn scheme_or_authority() {
        assert!(has_scheme_or_authority("https://example.test/"));
        assert!(has_scheme_or_authority("//example.test/"));
        assert!(!has_scheme_or_authority("edit.php?a=b:c"));
        assert!(!has_scheme_or_authority("mailto:x"));
    }

    #[test]
    fn php_keys() {
        assert_eq!(php_key("0"), PhpKey::Int(0));
        assert_eq!(php_key("01"), PhpKey::Str(b"01".to_vec()));
        assert_eq!(php_key("normal"), PhpKey::Str(b"normal".to_vec()));
    }
}

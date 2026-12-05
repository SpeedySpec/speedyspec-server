//! Where the Users list's actions send the browser: the list's own path for a query (`_wp_admin_users_list_path()`,
//! its transient arguments removed), the confirmation of a bulk Delete or Remove, and where a confirmed form returns
//! (the referer without its messages, or the list).

use speedyspec_admin::redirect_target;
use speedyspec_admin::text::{rest_referer, urlencode};
use speedyspec_admin_contracts::AdminReply;
use speedyspec_operation_contracts::Value;

use crate::UsersPorts;
use speedyspec_admin_shell::area::php_strval;

/// `_wp_admin_users_transient_args()`: the arguments of a Users list URL that are not the list's own.
const TRANSIENT_ARGS: [&str; 8] = [
    "update",
    "delete_count",
    "reset_count",
    "id",
    "_wpnonce",
    "_wp_http_referer",
    "wp_http_referer",
    "rest_route",
];

/// `array_diff_key( _wp_admin_comments_scalar_query( $list ), array_flip( _wp_admin_users_transient_args() ) )`: the
/// list's query, in its order: each scalar argument with a name, as a string (a boolean `'1'` or `''`), without the
/// transient arguments. Anything but an object (or array) is no query.
pub(crate) fn list_query(given: Option<&Value>) -> Vec<(String, String)> {
    let entries: Vec<(String, &Value)> = match given {
        Some(Value::Map(entries)) => entries.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Some(Value::List(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    };
    entries
        .into_iter()
        .filter(|(key, _)| !key.is_empty() && !TRANSIENT_ARGS.contains(&key.as_str()))
        .filter_map(|(key, value)| php_strval(value).map(|value| (key, value)))
        .collect()
}

/// `_wp_admin_users_list_path( $query )`: `users.php`, with the query (`build_query( urlencode_deep( $query ) )`: the
/// values urlencoded, the names as they are) when there is one.
pub(crate) fn users_list_path(query: &[(String, String)]) -> String {
    if query.is_empty() {
        return "users.php".to_owned();
    }
    let pairs: Vec<String> = query
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencode(value)))
        .collect();
    format!("users.php?{}", pairs.join("&"))
}

/// `users.php?action={action}&users[]=…`: the confirmation screen of a Delete or Remove of `ids`.
pub(crate) fn confirmation_path(action: &str, ids: &[u64]) -> String {
    let users: Vec<String> = ids.iter().map(u64::to_string).collect();
    format!(
        "users.php?action={action}&users[]={}",
        users.join("&users[]=")
    )
}

/// `wp_parse_url( $url, PHP_URL_PATH )` followed by `?` and its query when it has one: a URL as a path of the site,
/// as the classic screen's request URI is.
pub(crate) fn site_path(url: &str) -> String {
    let rest = match url.split_once("://") {
        Some((_, after)) => after.find(['/', '?', '#']).map_or("", |at| &after[at..]),
        None => url,
    };
    let rest = rest.split('#').next().unwrap_or_default();
    match rest.split_once('?') {
        Some((path, query)) if !query.is_empty() => format!("{path}?{query}"),
        Some((path, _)) => path.to_owned(),
        None => rest.to_owned(),
    }
}

/// Where a confirmed Delete or Remove form returns (the controller's `redirect()`): the form's `wp_http_referer`
/// without the messages (`wp_http_referer`, `updated`, `delete_count`), made a URL (`_wp_admin_rest_referer()`);
/// without one, or with one on another host, `fallback` (the Users list).
pub(crate) fn form_redirect(p: &UsersPorts, referer: &str, fallback: &str) -> String {
    if referer.is_empty() {
        return fallback.to_owned();
    }
    let referer = p
        .helpers
        .remove_query_args(&["wp_http_referer", "updated", "delete_count"], referer);
    rest_referer(p.text.as_ref(), &referer, fallback)
}

/// `rest_ensure_response( wp_admin_redirect_target( $url, $fallback ) )`.
pub(crate) fn redirect_reply(p: &UsersPorts, url: &str, fallback: &str) -> AdminReply {
    AdminReply::ok(redirect_target(url, fallback, p.helpers.as_ref()).to_value())
}

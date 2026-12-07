//! Which REST route a request is for, and whether that is the admin API, decided as the reference's
//! `wp_admin_detect_admin_context()` (`AD/detached.php:321`) reads the request: the `rest_route` query var once the
//! request is parsed; else `$_GET['rest_route']` when it is set (a value that is not a string is no route); else the
//! `REQUEST_URI` path, `{home path}[index.php/]{REST prefix}/…`, so the pretty and the "almost pretty" (PATHINFO)
//! permalinks both match and a front-end URL that merely contains the namespace does not.
//!
//! One resolver for every caller: the `after_switch_theme` guard (which runs on `init`, before the request is parsed)
//! and the exit answer's CORS decision.
//!
//! The reference's front-controller check (`_wp_admin_is_front_controller()`) is not ported: the SpeedySpec worker
//! itself chooses which script serves a request.

use speedyspec_admin_contracts::NAMESPACE;
use speedyspec_hooks::{Key, Value};

use crate::php_array::get;
use crate::wp::{is_string, text_of};

/// What the route is read from, as PHP has it.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct RequestFacts {
    /// `$wp->query_vars['rest_route']`, when the request is parsed and it is not empty.
    pub query_var: Option<String>,
    /// `$_GET['rest_route']` when it is set: `Some(None)` when it is not a string.
    pub get_route: Option<Option<String>>,
    /// The `REQUEST_URI` path, query cut off.
    pub path: String,
    /// `rest_get_url_prefix()`.
    pub prefix: String,
    /// The home URL's path (`/`, `/blog/`), `None` when unknown.
    pub home_path: Option<String>,
}

/// Run in a closure: the exit handler evaluates it during shutdown, when the global scope's variables can no longer be
/// written, so it assigns none of its own.
const FACTS: &str = r#"
return ( static function () {
	$query_var = isset( $GLOBALS['wp'] ) && is_object( $GLOBALS['wp'] ) && ! empty( $GLOBALS['wp']->query_vars['rest_route'] ) ? (string) $GLOBALS['wp']->query_vars['rest_route'] : null;
	$get_route = isset( $_GET['rest_route'] ) ? ( is_string( $_GET['rest_route'] ) ? $_GET['rest_route'] : false ) : null;
	$uri       = isset( $_SERVER['REQUEST_URI'] ) && is_string( $_SERVER['REQUEST_URI'] ) ? $_SERVER['REQUEST_URI'] : '';
	$prefix    = function_exists( 'rest_get_url_prefix' ) ? rest_get_url_prefix() : 'wp-json';
	$home      = function_exists( 'get_option' ) ? get_option( 'home' ) : null;
	$home_path = is_string( $home ) && '' !== $home ? (string) parse_url( $home, PHP_URL_PATH ) : null;
	return [ $query_var, $get_route, (string) parse_url( $uri, PHP_URL_PATH ), (string) $prefix, '' === $home_path ? '/' : $home_path ];
} )();
"#;

/// The facts of the current request; empty when PHP cannot give them.
fn facts() -> RequestFacts {
    let Ok(Value::Array(items)) = speedyspec_php::eval("speedyspec://admin/request-route", FACTS)
    else {
        return RequestFacts::default();
    };
    let at = |i: i64| get(&items, &Key::Int(i)).cloned().unwrap_or(Value::Null);
    let text = |v: Value| is_string(&v).then(|| text_of(&v));
    RequestFacts {
        query_var: text(at(0)),
        get_route: match at(1) {
            Value::Null => None,
            v => Some(text(v)),
        },
        path: text_of(&at(2)),
        prefix: text_of(&at(3)),
        home_path: text(at(4)),
    }
}

/// The REST route `facts` name, `None` when they name none.
pub(crate) fn route_of(facts: &RequestFacts) -> Option<String> {
    if let Some(route) = facts.query_var.as_ref().filter(|r| !r.is_empty()) {
        return Some(route.clone());
    }
    if let Some(get_route) = &facts.get_route {
        return get_route
            .as_ref()
            .map(|route| format!("/{}", route.trim_start_matches('/')));
    }
    let prefix = facts.prefix.trim_matches('/');
    if prefix.is_empty() {
        return None;
    }
    let home = facts.home_path.as_deref().unwrap_or("/").trim_matches('/');
    let home = if home.is_empty() {
        "/".to_owned()
    } else {
        format!("/{home}/")
    };
    let rest = facts.path.strip_prefix(&home)?;
    let rest = rest.strip_prefix("index.php/").unwrap_or(rest);
    let route = rest.strip_prefix(prefix)?;
    match route {
        "" => Some("/".to_owned()),
        route if route.starts_with('/') => Some(route.to_owned()),
        _ => None,
    }
}

/// The REST route the current request is for, see the module docs.
pub(crate) fn request_route() -> Option<String> {
    route_of(&facts())
}

/// Whether `route` (leading slash optional) is in the admin API's namespace; routes match case-insensitively, as in
/// WordPress.
pub(crate) fn in_admin_namespace(route: &str) -> bool {
    let route = format!("/{}", route.trim_start_matches('/')).to_ascii_lowercase();
    route
        .strip_prefix(&format!("/{NAMESPACE}"))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether the current request is for the admin API (the reference's `wp_is_admin_api_request()`).
pub(crate) fn is_admin_api_request() -> bool {
    request_route().as_deref().is_some_and(in_admin_namespace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(path: &str, home: Option<&str>) -> RequestFacts {
        RequestFacts {
            path: path.into(),
            prefix: "wp-json".into(),
            home_path: home.map(Into::into),
            ..RequestFacts::default()
        }
    }

    fn admin(facts: &RequestFacts) -> bool {
        route_of(facts).as_deref().is_some_and(in_admin_namespace)
    }

    #[test]
    fn pretty_and_almost_pretty_paths_match() {
        assert!(admin(&path("/wp-json/ss-admin-api/v1/router", Some("/"))));
        assert!(admin(&path(
            "/index.php/wp-json/ss-admin-api/v1/router",
            Some("/")
        )));
        assert!(admin(&path("/wp-json/ss-admin-api/v1", None)));
        assert!(admin(&path(
            "/blog/wp-json/ss-admin-api/v1/x",
            Some("/blog/")
        )));
        assert!(admin(&path(
            "/blog/index.php/wp-json/ss-admin-api/v1/x",
            Some("/blog")
        )));
    }

    #[test]
    fn other_paths_do_not() {
        assert!(!admin(&path("/wp-json/wp/v2/posts", Some("/"))));
        assert!(!admin(&path("/wp-json/ss-admin-api/v10", Some("/"))));
        assert!(!admin(&path("/page/wp-json/ss-admin-api/v1/x", Some("/"))));
        assert!(!admin(&path("/wp-json/ss-admin-api/v1/x", Some("/blog/"))));
        assert!(!admin(&path("/wp-jsonx/ss-admin-api/v1/x", Some("/"))));
        assert!(!admin(&path("/x.php/wp-json/ss-admin-api/v1/x", Some("/"))));
    }

    #[test]
    fn the_query_wins_and_a_non_string_one_is_no_route() {
        let mut facts = path("/wp-json/ss-admin-api/v1/router", Some("/"));
        facts.get_route = Some(Some("/wp/v2/posts".into()));
        assert!(!admin(&facts));
        facts.get_route = Some(None);
        assert_eq!(route_of(&facts), None);
        facts.get_route = Some(Some("ss-admin-api/v1/router".into()));
        assert_eq!(route_of(&facts).as_deref(), Some("/ss-admin-api/v1/router"));
        facts.query_var = Some("/ss-admin-api/v1/menu".into());
        assert_eq!(route_of(&facts).as_deref(), Some("/ss-admin-api/v1/menu"));
    }
}

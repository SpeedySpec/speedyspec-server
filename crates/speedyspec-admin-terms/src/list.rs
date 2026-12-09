//! The query and path of a terms list, as the list's answers read them (`_wp_admin_terms_list_query()`,
//! `_wp_admin_terms_list_path()`).

use speedyspec_admin::text::urlencode;
use speedyspec_admin_content::ScalarQuery;
use speedyspec_operation_contracts::Value;

/// `_wp_admin_terms_transient_args()`: the messages, the classic nonces and the REST route of a request with plain
/// permalinks.
pub const TRANSIENT_ARGS: [&str; 5] = [
    "message",
    "error",
    "_wpnonce",
    "_wp_http_referer",
    "rest_route",
];

/// `_wp_admin_terms_list_query( $query, $taxonomy )`: the list's scalar query without the transient arguments,
/// always of `taxonomy`. A given `taxonomy` keeps its place and takes the name; without one it is put first
/// (`array( 'taxonomy' => $taxonomy ) + $query`).
pub fn terms_list_query(list: &Value, taxonomy: &str) -> ScalarQuery {
    let mut query = ScalarQuery::from_list(list).without(&TRANSIENT_ARGS);
    match query.0.iter_mut().find(|(key, _)| key == "taxonomy") {
        Some(entry) => entry.1 = taxonomy.to_owned(),
        None => query
            .0
            .insert(0, ("taxonomy".to_owned(), taxonomy.to_owned())),
    }
    query
}

/// `_wp_admin_terms_list_path( $query )`: `edit-tags.php`, with `build_query( urlencode_deep( $query ) )` when the
/// query has arguments (the values `urlencode()`d, the keys as they are).
pub fn terms_list_path(query: &ScalarQuery) -> String {
    if query.is_empty() {
        return "edit-tags.php".to_owned();
    }
    let pairs: Vec<String> = query
        .0
        .iter()
        .map(|(key, value)| format!("{key}={}", urlencode(value)))
        .collect();
    format!("edit-tags.php?{}", pairs.join("&"))
}

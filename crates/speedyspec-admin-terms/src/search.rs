//! `terms/search` GET: the tag boxes' search (`get_items()`), over `wp_admin_search_terms()`.
//!
//! Patterns: Transaction Script ([`search_terms`], over `Taxonomies`, `Identity`, `Terms` and `ContentHelpers`).

use speedyspec_admin_content::errors::port_failed;
use speedyspec_admin_content::{ContentPorts, ContentPortsFactory, HookArg, php_string};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::php_int;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_taxonomy_contracts::Terms;

use crate::args::parse_search_args;
use crate::errors::hook_failed;
use crate::permissions::check_search;
use crate::taxonomy::taxonomy_facts;

/// `wp_admin_search_terms( $taxonomy, $search, $number )`, answered as `get_items()` answers it: `{names}`.
///
/// The taxonomy is sanitized (`sanitize_key()`) and must be registered (`admin_terms_search_invalid_taxonomy`, 400;
/// `show_ui` is not checked), its `assign_terms` allowed (`admin_terms_search_forbidden`, 403). With `terms` unbound
/// the answer is `{names: [], unavailable: ["terms"]}` and neither filter fires (R7B-3). The search is the last of
/// the comma-separated names (the translated delimiter counts as a comma), trimmed; shorter in bytes than
/// `term_search_min_chars`, or with that minimum 0, it finds nothing and asks nothing. The names found pass through
/// `ajax_term_search_results`: a value that is not an array answers none, an array its values as strings, in order.
pub fn search_terms(
    p: &ContentPorts,
    user: Option<u64>,
    terms: Option<&dyn Terms>,
    taxonomy: &str,
    search: &str,
    number: u64,
) -> Result<Value, AdminError> {
    let taxonomy = p.helpers.sanitize_key(taxonomy);
    let Some(tax) = taxonomy_facts(p, &taxonomy)? else {
        return Err(error(
            "admin_terms_search_invalid_taxonomy",
            p.helpers.translate("Invalid taxonomy."),
            400,
        ));
    };
    if !p.identity.can(user, &tax.caps.assign_terms, &[]) {
        return Err(error(
            "admin_terms_search_forbidden",
            p.helpers
                .translate("Sorry, you are not allowed to assign terms in this taxonomy."),
            403,
        ));
    }
    let Some(terms) = terms else {
        return Ok(Value::map([
            ("names", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![Value::from("terms")])),
        ]));
    };

    let comma = p.helpers.translate_with_context(",", "tag delimiter");
    let mut search = search.to_owned();
    // `str_replace()` with an empty search answers the subject unchanged.
    if comma != "," && !comma.is_empty() {
        search = search.replace(&comma, ",");
    }
    if let Some((_, last)) = search.rsplit_once(',') {
        search = last.to_owned();
    }
    let search = search
        .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
        .to_owned();

    let min_chars = p
        .helpers
        .apply_filters_with(
            "term_search_min_chars",
            &[
                HookArg::Value(Value::Int(2)),
                HookArg::Taxonomy(taxonomy.clone()),
                HookArg::Value(Value::from(search.as_str())),
            ],
        )
        .map_err(|f| hook_failed(p, f))?;
    let min_chars = int(&min_chars);
    let short = i64::try_from(search.len()).is_ok_and(|len| len < min_chars);
    if min_chars == 0 || short {
        return Ok(names(Vec::new()));
    }

    let Ok(found) = terms.search_names(&taxonomy, &search, number) else {
        // R7B-4: get_terms()'s WP_Error is only an unregistered taxonomy, refused above.
        return port_failed(p);
    };
    let results = p
        .helpers
        .apply_filters_with(
            "ajax_term_search_results",
            &[
                HookArg::Value(Value::List(found.into_iter().map(Value::from).collect())),
                HookArg::Taxonomy(taxonomy),
                HookArg::Value(Value::from(search.as_str())),
            ],
        )
        .map_err(|f| hook_failed(p, f))?;
    Ok(names(match results {
        Value::List(values) => values.iter().map(strval).collect(),
        Value::Map(values) => values.values().map(strval).collect(),
        _ => Vec::new(),
    }))
}

/// `(int) $value`: an array is 0 when empty, 1 otherwise.
fn int(value: &Value) -> i64 {
    match value {
        Value::List(list) => i64::from(!list.is_empty()),
        Value::Map(map) => i64::from(!map.is_empty()),
        other => php_int(other),
    }
}

/// `strval( $value )`.
fn strval(value: &Value) -> Value {
    Value::from(php_string(value))
}

/// `array( 'names' => $names )`.
fn names(names: Vec<Value>) -> Value {
    Value::map([("names", Value::List(names))])
}

/// `terms/search` GET: the arguments (400), `get_items_permissions_check()` (401), then [`search_terms`]. A refusal
/// is answered as the `WP_Error` it is, its message as given.
pub(crate) struct SearchTerms {
    pub(crate) ports: ContentPortsFactory,
}

impl PlainRouteHandler for SearchTerms {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let user = call.user;
        let args = match parse_search_args(&p, call) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_search(&p, user)?;
        let taxonomy = args.get("taxonomy").map(php_string).unwrap_or_default();
        let search = args.get("q").map(php_string).unwrap_or_default();
        let number = args
            .get("number")
            .map_or(0, |n| u64::try_from(php_int(n)).unwrap_or(0));
        let terms = p.terms.clone();
        search_terms(&p, user, terms.as_deref(), &taxonomy, &search, number).map(AdminReply::ok)
    }
}

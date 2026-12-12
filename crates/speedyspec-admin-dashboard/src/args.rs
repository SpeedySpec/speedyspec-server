//! The routes' arguments, as `register_routes()` declares them, read and checked by the REST server before the
//! permission callback (`speedyspec_admin_content::parse_args`): 400 `rest_missing_callback_param` or
//! `rest_invalid_param`. And the raw `context` the admin context flags are set from, before any of it.

use speedyspec_admin_content::{ArgSpec, ArgType, Args, ContentPorts, parse_args};
use speedyspec_admin_contracts::{AdminCall, AdminContext, AdminReply};
use speedyspec_operation_contracts::Value;

/// `$context`: `site`, `network` or `user`, default `site`.
pub fn context_spec() -> ArgSpec {
    ArgSpec::new("context", ArgType::String)
        .one_of(&["site", "network", "user"])
        .default(Value::from("site"))
}

/// `$timezone`: a string, default `""`.
pub fn timezone_spec() -> ArgSpec {
    ArgSpec::new("timezone", ArgType::String).default(Value::from(""))
}

/// `GET dashboard`: `context`, `path` (a string, default `""`).
pub fn dashboard_specs() -> Vec<ArgSpec> {
    vec![
        context_spec(),
        ArgSpec::new("path", ArgType::String).default(Value::from("")),
    ]
}

/// `POST dashboard/quick-draft`: `title`, `content` (strings, default `""`) and `postId` (an integer of at least 0,
/// default 0). No `context`.
pub fn quick_draft_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::new("title", ArgType::String).default(Value::from("")),
        ArgSpec::new("content", ArgType::String).default(Value::from("")),
        ArgSpec::new("postId", ArgType::Integer)
            .minimum(0)
            .default(Value::Int(0)),
    ]
}

/// `dashboard/events`: `context` and `timezone`; a search (`POST`) also `location`, a required string.
pub fn events_specs(search: bool) -> Vec<ArgSpec> {
    let mut specs = vec![context_spec(), timezone_spec()];
    if search {
        specs.push(ArgSpec::new("location", ArgType::String).required());
    }
    specs
}

/// `GET dashboard/news`: `context`.
pub fn news_specs() -> Vec<ArgSpec> {
    vec![context_spec()]
}

/// `get_item_permissions_check()`'s context: `$request['context']` when it is a string, else `site`. After
/// [`parse_args`] it is one of the three.
pub fn context_of(args: &Args) -> AdminContext {
    args.str("context")
        .and_then(AdminContext::parse)
        .unwrap_or_default()
}

/// A route's `context` argument alone, checked as the REST server checks it, and the context it names.
pub fn context_arg(p: &ContentPorts, call: &AdminCall) -> Result<AdminContext, AdminReply> {
    parse_args(p, call, &[context_spec()]).map(|args| context_of(&args))
}

/// Whether the request's body is a form (`$_POST` is filled from it), not JSON.
fn form_body(call: &AdminCall) -> bool {
    call.header("content_type").is_some_and(|t| {
        let t = t.trim_start().to_ascii_lowercase();
        t.starts_with("application/x-www-form-urlencoded") || t.starts_with("multipart/form-data")
    })
}

/// The raw `context` `wp_admin_maybe_define_admin_context()` reads, from `array_merge( $_GET, $_POST )`: the form
/// body's when it has one (a JSON body is not in `$_POST`), else the query's; `None` when it is not a string.
pub fn raw_context(call: &AdminCall) -> Option<String> {
    let posted = if form_body(call) {
        call.body.get("context")
    } else {
        None
    };
    match posted.or_else(|| call.query.get("context")) {
        Some(Value::String(context)) => Some(context.clone()),
        _ => None,
    }
}

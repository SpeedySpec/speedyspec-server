//! The comment routes' arguments, as `WP_REST_Admin_Comments_Controller::register_routes()` declares them, read and
//! checked as `WP_REST_Server::dispatch` checks them before the permission callback
//! (`speedyspec_admin_content::parse_args`), and the request's own reads (`$request['id']`, `$request['screen']`).

use speedyspec_admin_content::{
    ArgSpec, ArgType, Args, ContentPorts, parse_args, screen_validator,
};
use speedyspec_admin_contracts::{AdminCall, AdminReply, AnswerFamily};
use speedyspec_operation_contracts::Value;

use crate::answer::CORE_BUILDERS;

/// `_wp_admin_comment_moderation_statuses()`: the `status` a `comments/{id}/status` request may send.
pub const MODERATION_STATUSES: [&str; 6] =
    ["approve", "unapprove", "spam", "unspam", "trash", "untrash"];

/// `get_list_args()`: the Comments list's query arguments, each a string.
pub const LIST_ARGS: [&str; 10] = [
    "comment_status",
    "comment_type",
    "p",
    "post_type",
    "user_id",
    "s",
    "orderby",
    "order",
    "paged",
    "mode",
];

/// A comment route-method pair, by the controller's callback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentRoute {
    /// `comments` GET (`get_items`).
    List,
    /// `comments/bulk` POST (`bulk_items`).
    Bulk,
    /// `comments/{id}` DELETE (`delete_item`).
    Delete,
    /// `comments/{id}` POST, PUT, PATCH (`update_item`).
    Edit,
    /// `comments/{id}/status` POST (`update_status`).
    Status,
    /// `comments/{id}/reply` POST (`create_reply`).
    Reply,
}

/// `get_answer_args()`: `screen` (default `dashboard`, `validate_screen`), `list` (default `[]`) and `referredby`.
fn answer_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::new("screen", ArgType::String)
            .default(Value::from("dashboard"))
            .validate(screen_validator(AnswerFamily::Comment, &CORE_BUILDERS)),
        ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
        ArgSpec::new("referredby", ArgType::String),
    ]
}

/// `get_edit_args()`'s `date`: the parts `aa`, `mm`, `jj`, `hh`, `mn` and `ss`, each a string or an integer, and
/// `hidden`, an object of the parts but `ss`; no other property.
fn date_type() -> ArgType {
    let part = || ArgType::Types(vec![ArgType::String, ArgType::Integer]);
    let parts = |names: &[&str]| -> Vec<(String, ArgType)> {
        names
            .iter()
            .map(|name| ((*name).to_owned(), part()))
            .collect()
    };
    let mut date = parts(&["aa", "mm", "jj", "hh", "mn", "ss"]);
    date.push((
        "hidden".to_owned(),
        ArgType::Shape(parts(&["aa", "mm", "jj", "hh", "mn"])),
    ));
    ArgType::Shape(date)
}

/// `get_edit_args()`.
fn edit_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::new("author", ArgType::String).required(),
        ArgSpec::new("email", ArgType::String).required(),
        ArgSpec::new("url", ArgType::String).required(),
        ArgSpec::new("content", ArgType::String).required(),
        ArgSpec::new("status", ArgType::String).one_of(&["1", "0", "spam"]),
        ArgSpec::new("date", date_type()),
        ArgSpec::new("parent", ArgType::Integer).minimum(0),
    ]
}

/// The route's arguments: the route's own `id` first, as `register_rest_route()` merges the route's common args
/// before the endpoint's.
pub fn specs(route: CommentRoute) -> Vec<ArgSpec> {
    let id = || ArgSpec::new("id", ArgType::Integer);
    let mut specs = match route {
        CommentRoute::List => {
            return LIST_ARGS
                .iter()
                .map(|name| ArgSpec::new(name, ArgType::String))
                .collect();
        }
        CommentRoute::Bulk => {
            return vec![
                ArgSpec::new("action", ArgType::String).required(),
                ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer))))
                    .default(Value::List(Vec::new())),
                ArgSpec::new("emptyStatus", ArgType::String).one_of(&["spam", "trash"]),
                ArgSpec::new("pagegenTimestamp", ArgType::String),
                ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
            ];
        }
        CommentRoute::Delete => vec![id()],
        CommentRoute::Edit => {
            let mut specs = vec![id()];
            specs.extend(edit_specs());
            specs
        }
        CommentRoute::Status => vec![
            id(),
            ArgSpec::new("status", ArgType::String)
                .one_of(&MODERATION_STATUSES)
                .required(),
        ],
        CommentRoute::Reply => vec![id(), ArgSpec::new("content", ArgType::String).required()],
    };
    specs.extend(answer_specs());
    specs
}

/// Reads and checks `call`'s arguments for `route`, as the REST server does before the permission callback. `Err`
/// is the reply: `rest_missing_callback_param` or `rest_invalid_param` (400), or what a failed `screen` check
/// answers.
pub fn parse(p: &ContentPorts, call: &AdminCall, route: CommentRoute) -> Result<Args, AdminReply> {
    parse_args(p, call, &specs(route))
}

/// `$request[ $name ]` before sanitizing: the body, the query, then the route's parameters (`get_parameter_order()`);
/// `null` is absent there.
pub fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    [
        call.body.get(name),
        call.query.get(name),
        call.path_params.get(name),
    ]
    .into_iter()
    .flatten()
    .find(|v| !matches!(v, Value::Null))
}

/// `(int) $request['id']`, `0` for anything that is not a non-negative integer (the route's pattern is digits, and
/// the `integer` argument refuses the rest before the permission check).
pub fn request_id(call: &AdminCall) -> u64 {
    match param(call, "id") {
        Some(Value::Int(id)) => u64::try_from(*id).unwrap_or(0),
        Some(Value::String(id)) => id.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

/// `$request['screen']` as the controller compares it: the string sent, else the default `dashboard`.
pub fn request_screen(call: &AdminCall) -> &str {
    match param(call, "screen") {
        Some(Value::String(screen)) => screen,
        _ => "dashboard",
    }
}

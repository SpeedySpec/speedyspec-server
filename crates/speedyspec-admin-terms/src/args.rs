//! The term routes' arguments, as the controller registers them, read and checked as `WP_REST_Server::dispatch`
//! checks them before the permission callback (`speedyspec_admin_content::parse_args`), and the controller's
//! `fields()`.

use indexmap::IndexMap;
use speedyspec_admin_content::{
    ArgSpec, ArgType, Args, ContentPorts, php_string, screen_validator, wp_slash,
};
use speedyspec_admin_contracts::{AdminCall, AdminReply, AnswerFamily};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

use crate::CORE_BUILDERS;

/// `wp_admin_term_fields()`: the fields the term writes take.
pub const TERM_FIELDS: [&str; 4] = ["name", "slug", "parent", "description"];

/// The fields Quick Edit keeps: `array_intersect( wp_admin_term_fields(), array( 'name', 'slug' ) )`.
pub const INLINE_FIELDS: [&str; 2] = ["name", "slug"];

/// A term route with arguments of the controller's `register_routes()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TermRoute {
    /// `terms` POST.
    Create,
    /// `terms/{id}/inline` POST.
    Inline,
    /// `terms/{id}` POST.
    Update,
    /// `terms/{id}` DELETE.
    Delete,
    /// `terms/bulk` POST.
    Bulk,
}

/// A term route's arguments after the REST server's checks, as the controller reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct TermArgs {
    /// `(int) $request['id']`, for the routes under `terms/{id}`.
    pub id: Option<u64>,
    /// `$request['taxonomy']`, as given (the permission check reads it).
    pub taxonomy: Value,
    /// `is_string( $request['screen'] ) ? $request['screen'] : 'edit-tags'`.
    pub screen: String,
    /// `is_array( $request['list'] ) ? $request['list'] : array()`.
    pub list: Value,
    /// `(string) $request['referer']`.
    pub referer: String,
    /// `(string) $request['action']` (bulk).
    pub action: String,
    /// `(array) $request['ids']` (bulk), as sanitized: integers.
    pub ids: Value,
    /// The request's parameters as `$request[ $name ]` reads them (sanitized, defaults applied), for [`fields`].
    pub fields: Value,
}

impl TermArgs {
    /// `(string) $request['taxonomy']`, once the permission check has found it a registered taxonomy's name.
    pub fn taxonomy_name(&self) -> String {
        match &self.taxonomy {
            Value::String(name) => name.clone(),
            _ => String::new(),
        }
    }
}

/// The route's arguments: the route's own `id` first, as `register_rest_route()` merges the route's common args
/// before the endpoint's.
fn specs(route: TermRoute) -> Vec<ArgSpec> {
    let id = || ArgSpec::new("id", ArgType::Integer);
    let taxonomy = || ArgSpec::new("taxonomy", ArgType::String).required();
    let screen = || {
        ArgSpec::new("screen", ArgType::String)
            .default(Value::from("edit-tags"))
            .validate(screen_validator(AnswerFamily::Term, &CORE_BUILDERS))
    };
    let list = || ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new()));
    let referer = || ArgSpec::new("referer", ArgType::String).default(Value::from(""));
    let name = || ArgSpec::new("name", ArgType::String);
    let slug = || ArgSpec::new("slug", ArgType::String);
    let parent = || ArgSpec::new("parent", ArgType::Integer);
    let description = || ArgSpec::new("description", ArgType::String);
    match route {
        TermRoute::Create => vec![
            taxonomy(),
            // Not required: an empty name gets wp_insert_term()'s own error, as the add form.
            name().default(Value::from("")),
            slug(),
            parent(),
            description(),
            screen(),
            list(),
        ],
        TermRoute::Bulk => vec![
            taxonomy(),
            ArgSpec::new("action", ArgType::String).required(),
            ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer))))
                .default(Value::List(Vec::new())),
            list(),
        ],
        TermRoute::Update => vec![
            id(),
            taxonomy(),
            name(),
            slug(),
            parent(),
            description(),
            referer(),
        ],
        TermRoute::Delete => vec![id(), taxonomy(), screen(), list(), referer()],
        TermRoute::Inline => vec![id(), taxonomy(), name(), slug(), screen(), list()],
    }
}

/// Reads and checks `call`'s arguments for `route`, as the REST server does before the permission callback. `Err`
/// is the reply: `rest_missing_callback_param` or `rest_invalid_param` (400), or what a failed `screen` check
/// answers.
pub fn parse_args(
    p: &ContentPorts,
    call: &AdminCall,
    route: TermRoute,
) -> Result<TermArgs, AdminReply> {
    let args = speedyspec_admin_content::parse_args(p, call, &specs(route))?;
    Ok(term_args(&args))
}

/// The arguments of `terms/search` GET: `taxonomy` (required), `q` (default `''`) and `number` (an integer, at
/// least 0, default 0).
pub fn parse_search_args(p: &ContentPorts, call: &AdminCall) -> Result<Args, AdminReply> {
    let specs = [
        ArgSpec::new("taxonomy", ArgType::String).required(),
        ArgSpec::new("q", ArgType::String).default(Value::from("")),
        ArgSpec::new("number", ArgType::Integer)
            .minimum(0)
            .default(Value::Int(0)),
    ];
    speedyspec_admin_content::parse_args(p, call, &specs)
}

fn term_args(args: &Args) -> TermArgs {
    let list = match args.get("list") {
        Some(list @ (Value::List(_) | Value::Map(_))) => list.clone(),
        _ => Value::List(Vec::new()),
    };
    let ids = match args.get("ids") {
        Some(Value::List(ids)) => Value::List(ids.clone()),
        Some(Value::Null) | None => Value::List(Vec::new()),
        Some(other) => Value::List(vec![other.clone()]),
    };
    TermArgs {
        id: args.get("id").map(|id| match id {
            Value::Int(i) => u64::try_from(*i).unwrap_or(0),
            _ => 0,
        }),
        taxonomy: args.get("taxonomy").cloned().unwrap_or(Value::Null),
        screen: args.str("screen").unwrap_or("edit-tags").to_owned(),
        list,
        referer: args.get("referer").map(php_string).unwrap_or_default(),
        action: args.get("action").map(php_string).unwrap_or_default(),
        ids,
        fields: Value::Map(args.0.clone()),
    }
}

/// The controller's `fields( $request, $names )`: each of `names` the request has set (`isset`, so not `null`) to a
/// scalar, made a string as `(string)` makes it (`-1` is `"-1"`, `true` `"1"`, `false` `""`), in `names` order.
pub fn fields(values: &Value, names: &[&str]) -> IndexMap<String, String> {
    names
        .iter()
        .filter_map(|name| match values.get(name) {
            Some(Value::Null | Value::List(_) | Value::Map(_)) | None => None,
            Some(value) => Some(((*name).to_owned(), php_string(value))),
        })
        .collect()
}

/// `wp_slash( $fields )`, as the PHP array the term writes take, in the fields' order.
pub fn slashed(fields: &IndexMap<String, String>) -> PhpValue {
    PhpValue::Array(
        fields
            .iter()
            .map(|(name, value)| {
                (
                    PhpKey::Str(name.as_bytes().to_vec()),
                    PhpValue::Str(wp_slash(value).into_bytes()),
                )
            })
            .collect(),
    )
}

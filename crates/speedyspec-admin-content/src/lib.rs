#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`ContentPorts`] holds what every content route reads through, built per request by `speedyspec-admin-php`
//!   ([`ContentPortsFactory`]); [`ContentHelpers`] are the WordPress helpers still called in PHP.
//! - [`form_values`] makes a request's JSON fields the classic form's strings ([`FormValues`]).
//! - [`ScalarQuery`] is a list's query (`_wp_admin_comments_scalar_query()`); [`absint_ids`] a bulk action's ids.
//! - [`posts_sendback`] and [`media_location`] are where a bulk action of a list starts from.
//! - [`parse_args`] reads and checks a route's arguments as the REST server does, before the permission check;
//!   [`validate_screen`] is the controllers' `screen` check.
//! - [`errors`] gives the REST errors the content routes answer, and the rule for a write's helper failures
//!   ([`errors::run_write`]).
//! - [`comments`] holds the comment pieces the Dashboard and the comment routes share (the row, the views, the
//!   glance, a moderation route's request).
//! - [`operation`] builds an area's operations, on the shell's model: each area crate exports
//!   `<area>_registrar( ports ) -> Registrar` and `<area>_operations( ports ) -> Vec<ContentOperation>`.
//!
//! Patterns: Ports and Adapters ([`ContentPorts`], [`ContentHelpers`]); Value Objects ([`FormValues`],
//! [`ScalarQuery`], [`Args`]); Interpreter ([`parse_args`] over an [`ArgSpec`] list); Strategy (a route's own
//! validate callback, [`ArgValidator`]; the answer builders per screen behind `AnswerBuilders`); Adapter
//! ([`TextRedirects`]).

mod answers;
mod args;
pub mod comments;
pub mod errors;
mod form;
mod operations;
mod permissions;
mod php;
mod ports;
mod query;
mod sendback;

pub use answers::{screen_validator, validate_screen};
pub use args::{ArgRefusal, ArgSpec, ArgType, ArgValidator, Args, parse_args};
pub use form::{FormShapeError, FormValue, FormValues, form_values};
pub use operations::{ContentOperation, operation, route_name};
pub use permissions::check_upload_files;
pub use php::{
    addslashes as wp_slash, float_string as php_float_string, from_php_value, int as php_int,
    integer_key, numeric_string, php_string, php_value, returned,
};
pub use ports::{
    ContentHelpers, ContentPorts, ContentPortsFactory, HookArg, PostTypeInfo, TextRedirects,
    UploadedFile,
};
pub use query::{ScalarQuery, absint_ids};
pub use sendback::{
    MEDIA_MESSAGE_ARGS, MEDIA_TRANSIENT_ARGS, POSTS_MESSAGE_ARGS, POSTS_TRANSIENT_ARGS,
    media_location, posts_sendback,
};

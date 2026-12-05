#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! The admin's extension routes under `ss-admin-api/v1`, as plain Rust over ports: [`ExtensionPorts`] holds the area
//! contracts (an unbound area is `None` and its route answers as unavailable, [`require`]), the WordPress helpers
//! still in PHP ([`ExtensionHelpers`]), WordPress's hooks (the shell's `ShellHooks`), the write runner
//! ([`WriteRunner`]), the extension guard ([`ExtensionGuard`]) and the request's uploaded files ([`RequestFiles`]).
//!
//! What every route shares: [`ExtError`] (a `WP_Error` with its data) and the checks made first ([`not_logged_in`],
//! [`check_capability`]); [`validate_file`], WordPress's path check, in Rust; the list query a plugin write returns
//! to ([`scalar_query`], [`list_query`]) and its location ([`plugin_list_location`]); and the reads of a directory
//! answer ([`php_value`], [`str_field`]).

mod directory;
mod errors;
mod locations;
mod paths;
mod ports;
mod value;

pub use directory::str_field;
pub use errors::{
    ExtError, PHP_ERROR_CODE, PHP_EXCEPTION_CODE, check_capability, checked, failed,
    invalid_params, missing_params, not_logged_in, require,
};
pub use locations::plugin_list_location;
pub use paths::{list_query, scalar_query, validate_file};
pub use ports::{
    ExtensionGuard, ExtensionHelpers, ExtensionPorts, ExtensionPortsFactory, GuardContext,
    GuardEnding, GuardExitAnswer, Guarded, KsesList, RequestFiles, WriteRunner,
};
pub use value::php_value;

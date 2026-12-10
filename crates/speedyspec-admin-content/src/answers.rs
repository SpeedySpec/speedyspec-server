//! The controllers' `validate_screen()`: a `screen` argument must name a screen that has an answer builder, after
//! the family's `wp_admin_{post,term,comment}_answer_builders` filter (which validation fires, defaults included).

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminReply, AnswerFamily, CoreBuilder};
use speedyspec_admin_shell::errors::{InvalidParam, error_reply};
use speedyspec_operation_contracts::Value;

use crate::ContentPorts;
use crate::args::{ArgRefusal, ArgValidator};
use crate::errors::invalid_params;

/// `validate_screen( $value, $request, $param )` as the REST server answers it: the screen, or `rest_invalid_param`
/// (400, "Invalid parameter(s): screen", `data.params.screen` "screen is not one of edit-tags, term.").
pub fn validate_screen(
    ports: &ContentPorts,
    family: AnswerFamily,
    core: &[CoreBuilder],
    param: &str,
    value: &Value,
) -> Result<String, AdminReply> {
    match check_screen(ports, family, core, param, value) {
        Ok(()) => Ok(match value {
            Value::String(screen) => screen.clone(),
            _ => unreachable!("a screen that passed is a string"),
        }),
        Err(ArgRefusal::Invalid(refusal)) => Err(invalid_params(ports, &[*refusal])),
        Err(ArgRefusal::Failed(e)) => Err(error_reply(e)),
        Err(ArgRefusal::Refused) => unreachable!("validate_screen refuses with a WP_Error"),
    }
}

/// `validate_screen` as a `screen` argument's validate callback, for [`parse_args`](crate::parse_args).
pub fn screen_validator(family: AnswerFamily, core: &'static [CoreBuilder]) -> ArgValidator {
    Rc::new(move |ports, value, param| check_screen(ports, family, core, param, value))
}

/// `validate_screen()` itself: the family's screens (the filter fires), then `value` must be one of them.
fn check_screen(
    ports: &ContentPorts,
    family: AnswerFamily,
    core: &[CoreBuilder],
    param: &str,
    value: &Value,
) -> Result<(), ArgRefusal> {
    let screens = ports
        .answers
        .screens(family, core)
        .map_err(ArgRefusal::Failed)?;
    if matches!(value, Value::String(screen) if screens.contains(screen)) {
        return Ok(());
    }
    let message = ports
        .helpers
        .translate("%1$s is not one of %2$s.")
        .replacen("%1$s", param, 1)
        .replacen("%2$s", &screens.join(", "), 1);
    Err(ArgRefusal::Invalid(Box::new(InvalidParam {
        name: param.to_owned(),
        code: "rest_invalid_param".to_owned(),
        message,
        data: Value::map([("status", Value::Int(400))]),
    })))
}

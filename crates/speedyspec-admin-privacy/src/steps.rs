//! What the exporter and eraser steps share: the route (`export_item()`, `erase_item()` with
//! `step_permissions_check()` and `step()`), the request a step is for (`_wp_admin_privacy_step_request()`), its
//! refusal (`_wp_admin_privacy_step_error()`) and the rules of its answer (`_wp_admin_privacy_rest_step()`).
//!
//! A route checks its arguments, then the capability of its type with the Ajax handlers' text, before any id is
//! read; then the id is kept to a request of that type ([`request_ids`]), before anything changes; then, without the
//! requests or core's step filters (`PersonalDataPages`), it answers 501 `privacy` and runs nothing (an export without
//! core's file writer would answer `done` with no file). The step runs in the write scope (`_wp_admin_rest_write()`),
//! inside the step bracket (`PrivacyStep`, `_wp_admin_privacy_rest_step()`).
//!
//! Patterns: Template Method (one route, the step its variable part: [`Step`]); Strategy ([`Step::Export`],
//! [`Step::Erase`]); Transaction Script (`export_page`, `erase_page`).

use std::cell::RefCell;

use speedyspec_admin::text::{inline_markup, rest_text_error};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler, StepEnd};
use speedyspec_admin_shell::area::{RouteArgs, failure, php_strval};
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::{ShellFailure, truthy};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::{RequestId, RequestType, UserRequest};

use crate::errors::{AREA, WRITE_PREFIX, forbidden, unavailable, write_failed};
use crate::ids::request_ids;
use crate::permissions::{allowed, check_logged_in};
use crate::{PrivacyPorts, PrivacyPortsFactory, route_id};

/// `privacy_step_failed`: a refusal of the step, or its `wp_send_json_error()`.
const STEP_FAILED: &str = "privacy_step_failed";
/// `privacy_step_died`: any other `wp_die()`.
const STEP_DIED: &str = "privacy_step_died";
/// The text of a die without a message (classic's generic Ajax text).
const DIED_MESSAGE: &str = "An error has occurred. Please reload the page and try again.";

/// A step's page answer, in the routes' form.
#[derive(Clone, Debug, PartialEq)]
pub enum StepAnswer {
    /// An export page: the page answer, its `url` kept only for an http(s) scheme.
    Export(Value),
    /// An erase page, normalised (`wp_admin_privacy_rest_erase_page()`).
    Erase {
        items_removed: bool,
        items_retained: bool,
        /// Each message as inline markup.
        messages: Vec<String>,
        done: bool,
    },
}

impl StepAnswer {
    /// `wp_admin_privacy_rest_export_page()`'s answer: `url` unset unless it is text whose scheme is http(s).
    pub(crate) fn export(answer: Value) -> Self {
        let Value::Map(mut page) = answer else {
            return StepAnswer::Export(answer);
        };
        let keep = match page.get("url") {
            // `isset()`: a null url is left as it is.
            None | Some(Value::Null) => true,
            Some(Value::String(url)) => {
                matches!(scheme(url).as_deref(), Some("http" | "https"))
            }
            Some(_) => false,
        };
        if !keep {
            page.shift_remove("url");
        }
        StepAnswer::Export(Value::Map(page))
    }

    /// `wp_admin_privacy_rest_erase_page()`'s answer: the four keys, a page answer that is no array giving the
    /// empty one; `messages` cast to an array, its values in order, each scalar as text (anything else `''`) through
    /// `_wp_admin_inline_markup()`.
    pub(crate) fn erase(p: &PrivacyPorts, answer: &Value) -> Self {
        let field = |key: &str| match answer {
            Value::Map(page) => page.get(key),
            _ => None,
        };
        let flag = |key: &str| field(key).is_some_and(truthy);
        let messages = match field("messages") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::List(items)) => items.iter().collect(),
            Some(Value::Map(items)) => items.values().collect(),
            Some(one) => vec![one],
        };
        StepAnswer::Erase {
            items_removed: flag("items_removed"),
            items_retained: flag("items_retained"),
            messages: messages
                .into_iter()
                .map(|message| {
                    let text = php_strval(message).unwrap_or_default();
                    inline_markup(p.text.as_ref(), Some(&text))
                })
                .collect(),
            done: flag("done"),
        }
    }

    pub(crate) fn into_value(self) -> Value {
        match self {
            StepAnswer::Export(answer) => answer,
            StepAnswer::Erase {
                items_removed,
                items_retained,
                messages,
                done,
            } => Value::map([
                ("items_removed", Value::Bool(items_removed)),
                ("items_retained", Value::Bool(items_retained)),
                (
                    "messages",
                    Value::List(messages.into_iter().map(Value::String).collect()),
                ),
                ("done", Value::Bool(done)),
            ]),
        }
    }
}

/// `strtolower( wp_parse_url( $url, PHP_URL_SCHEME ) )`: the scheme before the first `:`, when the text before it is
/// one (a letter, then letters, digits, `+`, `-` or `.`); `None` for a relative or protocol-relative URL.
fn scheme(url: &str) -> Option<String> {
    let (scheme, _) = url.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')))
    .then(|| scheme.to_ascii_lowercase())
}

/// How a step stopped before it answered: an end the bracket answers ([`StepEnd`]), or a failure of the write
/// (a port's error, or PHP throwing where the reference would throw): `privacy_write_failed`.
pub(crate) enum Halt {
    End(StepEnd),
    Failed(AdminError),
}

impl From<StepEnd> for Halt {
    fn from(end: StepEnd) -> Self {
        Halt::End(end)
    }
}

/// `_wp_admin_privacy_step_error( $text )`: the step's refusal, its message the text.
pub(crate) fn refused(text: String) -> Halt {
    Halt::End(StepEnd::Refused {
        data: Value::String(text.clone()),
        message: text,
    })
}

/// What plugin code's failure ends a step with: a die is the step's (the bracket finds what it sent or its message);
/// an exception is the write's failure, as the reference's `catch ( Throwable )` in `_wp_admin_rest_write()`.
pub(crate) fn plugin_failed(p: &PrivacyPorts, failure: ShellFailure) -> Halt {
    match failure {
        ShellFailure::Died { message, .. } => Halt::End(StepEnd::Died { message }),
        ShellFailure::Thrown { .. } => Halt::Failed(write_failed(p)),
    }
}

/// `_wp_admin_privacy_step_request( $request_id, $action_name )`: the request, of `kind`, with a valid email
/// address; refused with classic's text otherwise.
pub(crate) fn step_request(
    p: &PrivacyPorts,
    id: u64,
    kind: RequestType,
) -> Result<UserRequest, Halt> {
    let requests = p
        .requests
        .as_ref()
        .ok_or_else(|| Halt::Failed(unavailable(AREA)))?;
    let request = requests
        .get(RequestId(id))
        .map_err(|_| Halt::Failed(write_failed(p)))?;
    let Some(request) = request.filter(|r| r.action_name == kind.as_str()) else {
        return Err(refused(p.helpers.translate("Invalid request type.")));
    };
    if !p.privacy_helpers.is_email(&request.email) {
        return Err(refused(p.helpers.translate(match kind {
            RequestType::Export => "A valid email address must be given.",
            RequestType::Erase => "Invalid email address in request.",
        })));
    }
    Ok(request)
}

/// `_wp_admin_privacy_rest_step()`'s answer rules:
/// - `Answered` is 200 with the answer;
/// - `Refused` is 400 `privacy_step_failed`, its text as inline markup;
/// - `Sent{success:true}` with an array is 200 with its data;
/// - `Sent{success:false}` is 400 `privacy_step_failed`, `_wp_admin_privacy_step_text( data )` as inline markup;
/// - anything else is 500 `privacy_step_died`, its message as inline markup, or classic's generic text.
pub(crate) fn step_reply(p: &PrivacyPorts, end: StepEnd) -> Result<AdminReply, AdminError> {
    let markup = |text: &str| inline_markup(p.text.as_ref(), Some(text));
    let message = match end {
        StepEnd::Answered(answer) => return Ok(ok(answer)),
        StepEnd::Refused { message, .. } => {
            return Err(error(STEP_FAILED, markup(&message), 400));
        }
        StepEnd::Sent {
            success: true,
            data: data @ (Value::List(_) | Value::Map(_)),
        } => return Ok(ok(data)),
        StepEnd::Sent {
            success: false,
            data,
        } => return Err(error(STEP_FAILED, markup(&step_text(&data)), 400)),
        StepEnd::Sent { .. } => String::new(),
        StepEnd::Died { message } => message,
    };
    Err(error(
        STEP_DIED,
        if message.is_empty() {
            p.helpers.translate(DIED_MESSAGE)
        } else {
            markup(&message)
        },
        500,
    ))
}

fn ok(body: Value) -> AdminReply {
    AdminReply {
        status: 200,
        body,
        headers: Vec::new(),
    }
}

/// `_wp_admin_privacy_step_text( $data )`: a scalar as text; an array (`wp_send_json_error()`'s list of
/// `{ code, message }`) as the scalar messages of its items, joined by spaces; anything else `''`.
fn step_text(data: &Value) -> String {
    let items: Vec<&Value> = match data {
        Value::List(items) => items.iter().collect(),
        Value::Map(items) => items.values().collect(),
        Value::Null => return String::new(),
        scalar => return php_strval(scalar).unwrap_or_default(),
    };
    items
        .into_iter()
        .filter_map(|item| match item {
            Value::Map(item) => item.get("message").and_then(php_strval),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The step a route runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Export,
    Erase,
}

impl Step {
    fn kind(self) -> RequestType {
        match self {
            Step::Export => RequestType::Export,
            Step::Erase => RequestType::Erase,
        }
    }
}

/// The handler of `ss-admin-api/privacy-export` and `ss-admin-api/privacy-erase`.
pub(crate) struct StepRoute {
    pub ports: PrivacyPortsFactory,
    pub step: Step,
}

impl PlainRouteHandler for StepRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let kind = self.step.kind();
        let mut args = RouteArgs::new(p.helpers.as_ref(), call);
        let _type = args.one_of("type", &[kind.as_str()], false);
        let index = args.required_integer(match self.step {
            Step::Export => "exporter",
            Step::Erase => "eraser",
        });
        let page = args.required_integer("page");
        let send_as_email = match self.step {
            Step::Export => args.boolean("sendAsEmail", false),
            Step::Erase => false,
        };
        if let Err(refused) = args.finish() {
            return Ok(refused);
        }
        // `step_permissions_check()`: the type's screen, with the Ajax handlers' text.
        check_logged_in(&p, call.user)?;
        if !allowed(&p, call.user, kind) {
            return Err(forbidden(
                p.helpers
                    .translate("Sorry, you are not allowed to perform this action."),
            ));
        }
        let ids = request_ids(&p, kind, &Value::Int(route_id(call)))?;
        if p.requests.is_none() || p.pages.is_none() {
            return Err(unavailable(AREA));
        }
        let id = ids[0];
        let reply = run_step(&p, &mut || match self.step {
            Step::Export => crate::export::export_page(&p, id, index, page, send_as_email),
            Step::Erase => crate::erase::erase_page(&p, id, index, page),
        })?;
        let answer = match self.step {
            Step::Export => StepAnswer::export(reply.body),
            Step::Erase => StepAnswer::erase(&p, &reply.body),
        };
        Ok(AdminReply {
            body: answer.into_value(),
            ..reply
        })
    }
}

/// The controller's `step()`: `_wp_admin_rest_write()` around `_wp_admin_privacy_rest_step()`, answered by
/// [`step_reply`]. The step's own errors are answered as they are (their message is inline markup already); the
/// scope's go through `_wp_admin_rest_text_error()`. A PHP exception the bracket throws on, and a port's error inside
/// the step, are `privacy_write_failed`.
fn run_step(
    p: &PrivacyPorts,
    step: &mut dyn FnMut() -> Result<Value, Halt>,
) -> Result<AdminReply, AdminError> {
    if let Some(met) = p.helpers.take_failure() {
        return Err(failure(p.helpers.as_ref(), met));
    }
    let failed: RefCell<Option<AdminError>> = RefCell::new(None);
    let mut reply = None;
    let written = p.writes_scope.run(WRITE_PREFIX, &mut || {
        let end = p.step.run(&mut || {
            step().map_err(|halt| match halt {
                Halt::End(end) => end,
                Halt::Failed(error) => {
                    failed.borrow_mut().get_or_insert(error);
                    StepEnd::Died {
                        message: String::new(),
                    }
                }
            })
        });
        if let Some(error) = failed.borrow_mut().take() {
            return Err(error);
        }
        reply = Some(step_reply(p, end.map_err(|_| write_failed(p))?)?);
        Ok(Value::Null)
    });
    let _inside_the_write = p.helpers.take_failure();
    match written {
        Ok(_) => Ok(reply.expect("the step answered")),
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) if code != STEP_FAILED && code != STEP_DIED => Err(rest_text_error(
            p.text.as_ref(),
            &code,
            &message,
            Some(status),
        )),
        Err(other) => Err(other),
    }
}

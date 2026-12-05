//! `GET ss-admin-api/v1/screens/{page}` (operation `ss-admin-api/screens-render`): a classic plugin page rendered as
//! `wp-admin/admin.php?page={page}` renders it ([`ScreenRun`]), answered as `{title, body, head, footer, notices,
//! scripts, styles, screen}`.
//!
//! `{page}` is one path segment, percent-encoded (the router's `legacy.screen` writes `/` as `%2F`); the other query
//! arguments are the page's `$_GET`. A redirect answers `{redirect, location}` as `wp_admin_redirect_target()` gives it
//! (the static admin follows `redirect`), a `wp_die()` its `wp_die` error with its status, and an `exit` the parts
//! printed before it.
//!
//! Pattern: Adapter (the printed page, [`ScreenOutcome`], as the route's JSON).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, FormPost, PlainRouteHandler, ScreenRender,
};
use speedyspec_operation_contracts::Value;

use super::{Printed, ScreenOutcome, ScreenRun};
use crate::errors::{checked, error, not_logged_in};
use crate::native_screen::{finish, list, script_value, scripts_unbound, style_value};
use crate::router::not_found;
use crate::session::caller;
use crate::{PortsFactory, ScreenExitAnswer, ShellPorts};

/// The handler of `ss-admin-api/screens-render`.
pub(crate) struct ScreensRender {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for ScreensRender {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_item(&ports, call);
        checked(&ports, answer)
    }
}

/// The page's parts as JSON: `{title, body, head, footer, notices: [{html, error}], scripts, styles, screen}`, the
/// scripts and styles as the screen assets list them.
pub(crate) fn rendered_value(render: &ScreenRender) -> Value {
    let notices = render
        .notices
        .iter()
        .map(|notice| {
            Value::map([
                ("html", Value::from(notice.html.as_str())),
                ("error", Value::Bool(notice.error)),
            ])
        })
        .collect();
    Value::map([
        ("title", Value::from(render.title.as_str())),
        ("body", Value::from(render.body.as_str())),
        ("head", Value::from(render.head.as_str())),
        ("footer", Value::from(render.footer.as_str())),
        ("notices", Value::List(notices)),
        ("scripts", list(&render.scripts, script_value)),
        ("styles", list(&render.styles, style_value)),
        ("screen", Value::from(render.screen.as_str())),
    ])
}

/// What the request answers when a hook of the page exits: the parts printed before the exit (`200`), with the areas
/// that were not available.
pub(crate) fn exit_answer(
    screen: String,
    hook_suffix: String,
    printed: Rc<RefCell<Printed>>,
    unavailable: Vec<&'static str>,
) -> ScreenExitAnswer {
    Rc::new(move |parts| {
        let render = printed.borrow().exited(&screen, &hook_suffix, parts);
        let reply = finish(rendered_value(&render), &unavailable);
        (reply.status, reply.body)
    })
}

/// A screen run's answer: the parts (with the areas that were not available), the redirect's target, or the die's
/// error with its message through `wp_kses_post()`.
pub(crate) fn answer(
    ports: &ShellPorts,
    outcome: ScreenOutcome,
    unavailable: &[&str],
) -> Result<AdminReply, AdminError> {
    match outcome {
        ScreenOutcome::Rendered(render) => Ok(finish(rendered_value(&render), unavailable)),
        ScreenOutcome::Redirect { location, .. } => {
            let target = redirect_target(
                &location,
                &ports.helpers.admin_url(),
                ports.helpers.as_ref(),
            );
            Ok(AdminReply::ok(target.to_value()))
        }
        // A PHP error: WordPress's fatal error handler's words, not an empty die.
        ScreenOutcome::Died { message, status } if message.is_empty() && status == 500 => {
            Err(error(
                "internal_server_error",
                ports
                    .helpers
                    .translate("There has been a critical error on this website."),
                500,
            ))
        }
        ScreenOutcome::Died { message, status } => {
            Err(error("wp_die", ports.helpers.kses_post(&message), status))
        }
    }
}

/// PHP's `rawurldecode()`: `%XX` decoded, `+` kept.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The route's `page`, decoded: one path segment, so a `/` in the slug comes as `%2F`.
pub(crate) fn page_param(call: &AdminCall) -> Option<String> {
    match call.path_params.get("page") {
        Some(Value::String(page)) => Some(percent_decode(page)).filter(|page| !page.is_empty()),
        _ => None,
    }
}

/// The request's query as the page's `$_GET`: its scalar arguments as PHP reads them as strings (not `rest_route`, the
/// REST server's own); `page` is the route's.
pub(crate) fn classic_query(call: &AdminCall) -> BTreeMap<String, String> {
    call.query
        .iter()
        .filter(|(key, _)| key.as_str() != "rest_route" && key.as_str() != "page")
        .filter_map(|(key, value)| {
            let text = match value {
                Value::String(s) => s.clone(),
                Value::Int(i) => i.to_string(),
                Value::Float(f) => f.to_string(),
                Value::Bool(b) => if *b { "1" } else { "" }.to_owned(),
                _ => return None,
            };
            Some((key.clone(), text))
        })
        .collect()
}

/// `GET screens/{page}`: signed in, then the page's run.
fn get_item(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let Some(user) = caller(call) else {
        return Err(not_logged_in(ports));
    };
    let page = page_param(call).ok_or_else(|| not_found(ports))?;
    let run = ScreenRun::new(ports, u64::try_from(user.0).ok());
    run_page(&run, &page, classic_query(call), None)
}

/// Runs plugin page `page` with `query` as its `$_GET` (and `post` as its `$_POST`), answered as `GET screens/{page}`
/// answers: the parts, a redirect's target or a die's error; with no screen bound, the empty parts and `screen` among
/// the unavailable areas (nothing of the page ran).
pub(crate) fn run_page(
    run: &ScreenRun<'_>,
    page: &str,
    query: BTreeMap<String, String>,
    post: Option<FormPost>,
) -> Result<AdminReply, AdminError> {
    let ports = run.ports();
    let mut unavailable = Vec::new();
    if scripts_unbound(ports) {
        unavailable.push("scripts");
    }
    match run.render(page, query, post) {
        Ok(outcome) => answer(ports, outcome, &unavailable),
        // No screen to run the page in: nothing of it ran.
        Err(AdminError::Unavailable { area }) if area == "screen" => {
            unavailable.insert(0, "screen");
            let empty = Printed::default().render("", Vec::new(), Vec::new());
            Ok(finish(rendered_value(&empty), &unavailable))
        }
        Err(other) => Err(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_as_rawurldecode() {
        assert_eq!(percent_decode("acme%2Fsettings.php"), "acme/settings.php");
        assert_eq!(percent_decode("a+b%20c"), "a+b c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("%C3%A9"), "é");
    }
}

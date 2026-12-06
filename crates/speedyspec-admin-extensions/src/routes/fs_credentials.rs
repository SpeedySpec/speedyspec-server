//! `GET ss-admin-api/v1/filesystem-credentials` (operation `ss-admin-api/filesystem-credentials`): the Connection
//! Information form a package page asks with before a write (`WP_REST_Admin_Filesystem_Credentials_Controller`,
//! `wp_admin_filesystem_credentials_form( '', false, false, array(), '', self_admin_url() )`). It writes nothing.
//!
//! The REST server checks `context` (`plugins` or `themes`, required) before the permission callback; then a signed-in
//! user needs any of the context's package capabilities. The `request_filesystem_credentials` filter answers first
//! (`needed` is then whether it answered `false`), the filesystem method decides the rest (`direct`: not needed).
//! With the `filesystem` area unbound the filter still runs; the form offers no types, locks nothing, is `needed`
//! unless the filter answered otherwise, and the answer lists `"unavailable": ["filesystem"]`.

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PlainRouteHandler, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_filesystem_contracts::{FsConstants, FsContext, FsMethod};

use crate::credentials::{
    FormError, FormValues, Submitted, filter_answer, form_data, merge, method_name,
};
use crate::routes::plugins::not_in_enum;
use crate::{
    ExtError, ExtensionPorts, ExtensionPortsFactory, ParamRefusal, checked, invalid_params,
    missing_params, not_logged_in,
};

/// The capabilities that open the form, by context: any of them.
const CAPABILITIES: [(&str, [&str; 3]); 2] = [
    (
        "plugins",
        ["install_plugins", "update_plugins", "delete_plugins"],
    ),
    (
        "themes",
        ["install_themes", "update_themes", "delete_themes"],
    ),
];

/// The handler of `ss-admin-api/filesystem-credentials`.
pub(crate) struct FsCredentialsRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for FsCredentialsRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_item(&ports, call);
        Ok(match checked(&ports, answer) {
            Ok(reply) => reply,
            Err(error) => error.into_reply(),
        })
    }
}

/// A request parameter as `WP_REST_Request` reads it: the body, then the query.
fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    call.body.get(name).or_else(|| call.query.get(name))
}

/// `context`, as `WP_REST_Request::has_valid_params()` checks it: required (a `null` is not set), a string, one of
/// the [`CAPABILITIES`]' contexts.
fn context(p: &ExtensionPorts, call: &AdminCall) -> Result<&'static str, ExtError> {
    let t = |text: &str| p.helpers.translate(text, None);
    match param(call, "context") {
        None | Some(Value::Null) => Err(missing_params(p, &["context"])),
        Some(Value::String(name)) => CAPABILITIES
            .iter()
            .map(|(context, _)| *context)
            .find(|context| context == name)
            .ok_or_else(|| {
                let contexts: Vec<&str> =
                    CAPABILITIES.iter().map(|(context, _)| *context).collect();
                invalid_params(p, &[("context", not_in_enum(p, "context", &contexts))])
            }),
        Some(_) => {
            let why = t("%1$s is not of type %2$s.")
                .replacen("%1$s", "context", 1)
                .replacen("%2$s", "string", 1);
            Err(invalid_params(
                p,
                &[(
                    "context",
                    ParamRefusal::with_param("rest_invalid_type", why, "context"),
                )],
            ))
        }
    }
}

fn get_item(p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
    let context = context(p, call)?;
    let user = call.user.filter(|u| *u > 0);
    if user.is_none() {
        return Err(not_logged_in(p.helpers.as_ref()));
    }
    let capabilities = CAPABILITIES
        .iter()
        .find(|(name, _)| *name == context)
        .map_or(&[][..], |(_, caps)| &caps[..]);
    if !capabilities
        .iter()
        .any(|cap| p.identity.can(user, cap, &[]))
    {
        return Err(ExtError::new(
            "rest_forbidden",
            p.helpers
                .translate("Sorry, you are not allowed to do that.", None),
            403,
        ));
    }
    let heading_level = if context == "plugins" { 1 } else { 2 };
    let body = credentials_form(p, heading_level).map_err(ExtError::from)?;
    Ok(AdminReply {
        status: 200,
        body,
        headers: Vec::new(),
    })
}

/// `wp_admin_filesystem_credentials_form()` for the plugins folder's parent (no context folder), posting to
/// `self_admin_url()`, with nothing submitted.
fn credentials_form(p: &ExtensionPorts, heading_level: u8) -> Result<Value, AdminError> {
    let form_post = p.helpers.admin_url_to("");
    let answer = filter_answer(p, &form_post, Value::Bool(false), "", false)?;
    let submitted = Submitted::default();
    let Some(fs) = &p.filesystem else {
        let merged = merge(p, &submitted, "", &FsConstants::default())?;
        let values = FormValues::of_merged(&merged);
        let mut form = form_data(
            p,
            &values,
            "",
            &FormError::None,
            "",
            None,
            &FsConstants::default(),
            heading_level,
        )?;
        form.needed = answer.is_none_or(|a| a == Value::Bool(false));
        return Ok(with_unavailable(form.to_value(), &["filesystem"]));
    };
    // `get_filesystem_method()` runs once: in the answer step when the filter did not answer, else in the form's.
    let method: FsMethod = fs.method(&FsContext::Path(String::new()), false);
    let kind = method_name(&method);
    let constants = fs.constants();
    let merged = merge(p, &submitted, kind, &constants)?;
    let values = FormValues::of_merged(&merged);
    let mut form = form_data(
        p,
        &values,
        kind,
        &FormError::None,
        "",
        Some(fs.transports()),
        &constants,
        heading_level,
    )?;
    form.needed = match answer {
        Some(answer) => answer == Value::Bool(false),
        None if kind == "direct" => false,
        None => !merged.complete(),
    };
    Ok(form.to_value())
}

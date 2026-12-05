//! The Themes routes that run theme code (`WP_REST_Admin_Themes_Controller`): `POST themes/resume`, `themes.php`'s
//! `resume` (`wp_admin_resume_theme()`), the paused theme's code included under the write runner and the extension
//! guard ([`GuardedRun`]).
//!
//! The checks come in this order: the argument; the signed-in user, `switch_themes` and `resume_theme` for the theme
//! (both refused with the resume text); a single site; the stylesheet's path ([`validate_file`]); then the `themes`
//! area and the theme ([`check_theme`]). `nonces` is needed only for the `_error_nonce` of the fatal error's location
//! (R9).

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_themes_contracts::{ThemeData, ThemeError};

use super::guarded::GuardedRun;
use super::plugins::{Arg, ArgKind, Given, answered, check_args, string_param};
use crate::builders::{INLINE_MARKUP, add_query_arg};
use crate::{
    ExtError, ExtensionPorts, ExtensionPortsFactory, GuardContext, check_capability, php_value,
    require, validate_file,
};

/// The prefix of the Themes routes' own error codes.
const PREFIX: &str = "theme";

/// `themes/resume`'s argument.
const RESUME_ARGS: [Arg; 1] = [Arg {
    name: "stylesheet",
    kind: ArgKind::String,
    required: true,
}];

/// `_wp_admin_valid_theme( $stylesheet )`: a stylesheet that `validate_file()` accepts (checked first, in Rust) of a
/// theme that exists (`themes` unbound: unavailable); else `theme_not_found`, 400.
pub(crate) fn check_theme(p: &ExtensionPorts, stylesheet: &str) -> Result<ThemeData, ExtError> {
    let not_found = || {
        ExtError::new(
            "theme_not_found",
            p.helpers
                .translate("The requested theme does not exist.", None),
            400,
        )
    };
    if stylesheet.is_empty() || validate_file(stylesheet, &[]) != 0 {
        return Err(not_found());
    }
    let themes = require(&p.themes, "themes")?;
    themes.get(stylesheet).ok_or_else(not_found)
}

/// `_wp_admin_theme_resume_fatal( $stylesheet, $location )`: `theme_resume_fatal`, 500, the classic message (inline
/// markup) and the target of `location` (the Themes page's error location with its `_error_nonce` when not given).
fn resume_fatal(p: &ExtensionPorts, stylesheet: &str, location: Option<&str>) -> ExtError {
    let h = p.helpers.as_ref();
    let location = match location {
        Some(location) => location.to_owned(),
        None => {
            let page = h.admin_url_to("themes.php?error=resuming");
            match &p.nonces {
                Some(nonces) => add_query_arg(
                    &page,
                    "_error_nonce",
                    &nonces.create(&format!("theme-resume-error_{stylesheet}")),
                ),
                None => page,
            }
        }
    };
    let target = redirect_target(&location, &h.admin_url_to("themes.php"), h);
    let message = h.kses(
        &h.translate(
            "Theme could not be resumed because it triggered a <strong>fatal error</strong>.",
            None,
        ),
        &INLINE_MARKUP,
    );
    ExtError::new("theme_resume_fatal", message, 500)
        .with("redirect", target.redirect.map_or(Value::Null, Value::from))
        .with("location", target.location.map_or(Value::Null, Value::from))
}

/// A `WP_Error` of the theme API as a route error: its data (an array) kept, its `status` read.
fn theme_error(error: ThemeError) -> ExtError {
    let data = match php_value(&error.data) {
        Value::Map(map) => map,
        _ => Default::default(),
    };
    ExtError::from_data(&error.code, error.message, data)
}

/// The handler of `ss-admin-api/themes-resume`.
pub(crate) struct ResumeRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for ResumeRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        Ok(answered(&ports, resume_item(&ports, call)))
    }
}

/// `resume_permissions_check()` then `resume_item()`.
fn resume_item(p: &ExtensionPorts, call: &AdminCall) -> Given {
    let ready = (|| {
        check_args(p, call, &RESUME_ARGS)?;
        let stylesheet = string_param(call, "stylesheet", "");
        let user = call.user.filter(|u| *u > 0);
        let message = "Sorry, you are not allowed to resume this theme.";
        check_capability(
            p,
            user,
            "switch_themes",
            &[],
            message,
            "theme_resume_forbidden",
        )?;
        check_capability(
            p,
            user,
            "resume_theme",
            &[Value::from(stylesheet.as_str())],
            message,
            "theme_resume_forbidden",
        )?;
        if p.multisite {
            return Err(ExtError::new(
                "theme_resume_multisite",
                p.helpers.translate("Could not resume the theme.", None),
                400,
            ));
        }
        let theme = check_theme(p, &stylesheet)?;
        let themes = require(&p.themes, "themes")?.clone();
        Ok((theme, themes))
    })();
    let (theme, themes) = match ready {
        Ok(ready) => ready,
        Err(error) => return Given::Checked(Err(error)),
    };
    let h = p.helpers.as_ref();
    let stylesheet = theme.stylesheet.as_str();
    let themes_page = h.admin_url_to("themes.php");
    let resumed = h.admin_url_to("themes.php?resumed=true");
    let run = GuardedRun::new(
        p,
        GuardContext::ThemeResume,
        resume_fatal(p, stylesheet, None),
        resumed.clone(),
        &themes_page,
        themes_page.clone(),
    )
    .with_fatal_at(|location| resume_fatal(p, stylesheet, Some(location)));
    let error_page = h.admin_url_to("themes.php?error=resuming");
    let result = p.writes.run(PREFIX, true, &mut || {
        run.code(&mut || {
            themes
                .resume(stylesheet, &error_page)
                .map(|()| Value::Null)
                .map_err(theme_error)
        })?;
        Ok(Value::from(resumed.as_str()))
    });
    if run.exited() {
        return Given::Guarded(run.answer(result));
    }
    let answer = result.map(|location| {
        let location = match &location {
            Value::String(location) => location.as_str(),
            _ => "",
        };
        redirect_target(location, &themes_page, h).to_value()
    });
    Given::Checked(Ok(run.answer(answer)))
}

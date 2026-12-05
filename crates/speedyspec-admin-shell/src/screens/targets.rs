//! Where a plugin screen's form posts to (Ruling R2), each as WordPress's own file handles the post (Strategy): the
//! page itself ([`PageTarget`], `admin.php?page={page}`), the Settings API's `options.php` ([`OptionsTarget`]) and
//! `admin-post.php` ([`AdminPostTarget`]).
//!
//! Each runs in the classic environment entered with the form: `$_GET` the action URL's query, `$_POST` the form's
//! fields and `$_REQUEST` both, slashed as `wp_magic_quotes()` leaves them, and all of it put back when the scope is
//! dropped (Memento). A redirect answers its `wp_admin_redirect_target()`, a `wp_die()` its error; an `exit` that ends
//! the script answers `204` (or the page's parts printed before it, for the page), and nothing calls PHP after it.
//! `admin-post.php` sets no screen, so it runs without the screen area; the page and `options.php` need it (501).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, AdminReply, FormPost, Interrupted, ScreenEntry, ScreenScope,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

use super::render::{answer, run_page};
use super::{ScreenOutcome, ScreenRun};
use crate::ShellPorts;
use crate::errors::{error, error_reply, failed, internal, not_logged_in};
use crate::native_screen::ExitAnswerGuard;
use crate::settings::form_values::value_of;
use crate::settings::{
    OptionsPageArgs, OptionsPageSettings, SettingsError, esc_html, form_values, update_options_page,
};

/// What a form posted to a plugin screen is handed to (Strategy).
pub trait PostTarget {
    /// Handles `form`, posted from plugin page `page`, for the run's user.
    fn post(&self, run: &ScreenRun, page: &str, form: FormPost) -> AdminReply;
}

/// The page itself (`admin.php?page={page}`, or the page's own URL): re-rendered as `wp-admin/admin.php` runs it, with
/// the form as its `$_POST` (its `admin_init` and `load-{hook}` callbacks read and save it), answered as
/// `GET screens/{page}` answers.
pub struct PageTarget;

impl PostTarget for PageTarget {
    fn post(&self, run: &ScreenRun, page: &str, form: FormPost) -> AdminReply {
        let ports = run.ports();
        if run.user().is_none() {
            return error_reply(not_logged_in(ports));
        }
        // A form no screen can take is not saved: 501, not the empty parts a GET answers.
        if ports.screens.is_none() {
            return error_reply(AdminError::Unavailable {
                area: "screen".into(),
            });
        }
        let query = form.query.clone();
        run_page(run, page, query, Some(form)).unwrap_or_else(error_reply)
    }
}

/// The core settings pages' option groups: their native pages save through their own settings routes (Ruling R13).
const CORE_OPTION_GROUPS: [&str; 7] = [
    "general",
    "discussion",
    "media",
    "reading",
    "writing",
    "permalink",
    "privacy",
];

/// `wp-admin/options.php`'s update branch: a Settings API form (`settings_fields()`) saved, then the redirect back to
/// the referring page with `settings-updated=true`.
pub struct OptionsTarget;

impl PostTarget for OptionsTarget {
    fn post(&self, run: &ScreenRun, _page: &str, form: FormPost) -> AdminReply {
        let ports = run.ports();
        let Some(user) = run.user() else {
            return error_reply(not_logged_in(ports));
        };
        // options.php runs in admin.php's screen: with no screen area, nothing of it runs (not even admin_init).
        if ports.screens.is_none() {
            return error_reply(AdminError::Unavailable {
                area: "screen".into(),
            });
        }
        // The save needs the settings area (the allowed options, the settings errors): 501 before anything runs.
        if ports.settings_allowed.is_none() || ports.settings_errors.is_none() {
            return error_reply(AdminError::Unavailable {
                area: "settings".into(),
            });
        }
        in_scope(
            ports,
            "options.php",
            &form,
            &["wp_settings_errors"],
            |scope| options_update(ports, scope, user, &form),
        )
    }
}

/// `wp-admin/admin-post.php`: `admin_init`, then the form's `action` as `admin_post_{action}` (signed in) or
/// `admin_post_nopriv_{action}` (signed out), or `admin_post`/`admin_post_nopriv` for none. The handler's redirect
/// answers its target; a handler that returns or exits answers `204`.
pub struct AdminPostTarget;

impl PostTarget for AdminPostTarget {
    fn post(&self, run: &ScreenRun, _page: &str, form: FormPost) -> AdminReply {
        let ports = run.ports();
        let signed_in = run.user().is_some();
        in_scope(ports, "admin-post.php", &form, &[], |scope| {
            admin_post(ports, scope, signed_in, &form)
        })
    }
}

/// `204 No Content`.
fn no_content() -> AdminReply {
    AdminReply {
        status: 204,
        body: Value::Null,
        headers: Vec::new(),
    }
}

/// Runs `steps` in the classic environment of `file` (`wp-admin/{file}`) entered with `form`, the `globals` they may
/// fill put back after them; an `exit` that ends the script answers `204`.
fn in_scope(
    ports: &ShellPorts,
    file: &str,
    form: &FormPost,
    globals: &[&str],
    steps: impl FnOnce(&dyn ScreenScope) -> Result<AdminReply, AdminError>,
) -> AdminReply {
    let _exit = ExitAnswerGuard::set(ports, Rc::new(|| (204, Value::Null)));
    let screen_id = file.strip_suffix(".php").unwrap_or(file);
    let entry = ScreenEntry {
        screen_id: screen_id.to_owned(),
        query: Default::default(),
        pagenow: Some(file.to_owned()),
        hook_suffix: Some(file.to_owned()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    let scope = match ports.classic.enter(&entry, Some(form)) {
        Ok(scope) => scope,
        Err(why) => return error_reply(why),
    };
    let restore_globals = ports.helpers.snapshot_globals(globals);
    let answered = steps(scope.as_ref());
    if scope.exited() {
        // The script is ending: the exit answer is the response, and nothing calls into PHP any more.
        return no_content();
    }
    drop(scope);
    restore_globals();
    answered.unwrap_or_else(error_reply)
}

/// What an interrupted step answers: a redirect's target, a die's error, `204` for an exit.
fn interrupted(ports: &ShellPorts, why: Interrupted) -> Result<AdminReply, AdminError> {
    match why {
        Interrupted::Redirect { location, status } => {
            answer(ports, ScreenOutcome::Redirect { location, status }, &[])
        }
        Interrupted::Died { message, status } => {
            answer(ports, ScreenOutcome::Died { message, status }, &[])
        }
        Interrupted::Exited => Ok(no_content()),
    }
}

/// A `wp_die( $message, '', $status )` the target itself calls.
fn die(ports: &ShellPorts, message: String, status: u16) -> Result<AdminReply, AdminError> {
    answer(ports, ScreenOutcome::Died { message, status }, &[])
}

/// The failure a helper met (its filters died or threw): PHP would have stopped there.
fn stop_on_failure(ports: &ShellPorts) -> Result<(), AdminError> {
    match ports.helpers.take_failure() {
        Some(failure) => Err(failed(ports, failure)),
        None => Ok(()),
    }
}

/// PHP's `addslashes()`, as `wp_magic_quotes()` leaves `$_REQUEST`'s strings.
fn slashed(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\'' | '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out
}

/// `! empty( $_REQUEST[ $name ] ) ? sanitize_text_field( $_REQUEST[ $name ] ) : ''`: the posted field over the query
/// argument, slashed as `$_REQUEST` holds it; an array sanitizes to `''`.
fn request_text(
    ports: &ShellPorts,
    values: &[(String, HookValue)],
    form: &FormPost,
    name: &str,
) -> Result<String, AdminError> {
    let raw = match value_of(values, name) {
        Some(HookValue::Str(text)) => Some(text.clone()),
        Some(_) => Some(String::new()),
        None => form.query.get(name).cloned(),
    };
    let text = match raw.filter(|text| !text.is_empty() && text != "0") {
        Some(text) => ports.helpers.sanitize_text_field(&slashed(&text)),
        None => String::new(),
    };
    stop_on_failure(ports)?;
    Ok(text)
}

/// `admin_init`, when it has not fired in this request.
fn admin_init(ports: &ShellPorts, scope: &dyn ScreenScope) -> Result<(), Interrupted> {
    if ports.helpers.defer_admin_init() {
        scope.do_action("admin_init", &[])?;
    }
    Ok(())
}

/// `wp-admin/options.php` for `action=update`, after `wp-admin/admin.php` (`admin_init`, the current screen).
fn options_update(
    ports: &ShellPorts,
    scope: &dyn ScreenScope,
    user: u64,
    form: &FormPost,
) -> Result<AdminReply, AdminError> {
    let helpers = ports.helpers.as_ref();
    if let Err(why) = admin_init(ports, scope) {
        return interrupted(ports, why);
    }
    scope.set_screen()?;
    let mut values = form_values(form);
    let action = request_text(ports, &values, form, "action")?;
    let mut option_page = request_text(ports, &values, form, "option_page")?;
    // This is for back compat and will eventually be removed.
    if option_page.is_empty() {
        option_page = "options".to_owned();
    }
    if CORE_OPTION_GROUPS.contains(&option_page.as_str()) {
        return Err(error(
            "ss_admin_core_option_page",
            helpers.translate("This settings page saves through its own settings route."),
            400,
        ));
    }

    let capability = ports
        .hooks
        .apply_filters(
            &format!("option_page_capability_{option_page}"),
            &[Value::from("manage_options")],
        )
        .map_err(|failure| failed(ports, failure))?;
    let capability = match capability {
        Value::String(capability) => capability,
        _ => String::new(),
    };
    if !ports.identity.can(Some(user), &capability, &[]) {
        let message = format!(
            "<h1>{}</h1><p>{}</p>",
            helpers.translate("You need a higher level of permission."),
            helpers.translate("Sorry, you are not allowed to manage options for this site."),
        );
        return die(ports, message, 403);
    }
    if action != "update" {
        return Err(error(
            "ss_admin_invalid_action",
            helpers.translate("A settings form must post the update action."),
            400,
        ));
    }

    // check_admin_referer().
    let unregistered = option_page == "options" && value_of(&values, "option_page").is_none();
    let nonce_action = if unregistered {
        "update-options".to_owned()
    } else {
        format!("{option_page}-options")
    };
    if let Some(refused) = check_admin_referer(ports, scope, &values, form, &nonce_action)? {
        return Ok(refused);
    }

    // Checked bound before the scope was entered (`OptionsTarget::post`).
    let (Some(allowed), Some(settings_errors)) = (&ports.settings_allowed, &ports.settings_errors)
    else {
        return Err(AdminError::Unavailable {
            area: "settings".into(),
        });
    };
    // A filter that died or threw answers as phase 2 answered it (its die, or the fatal error), when the helpers
    // captured it; otherwise the failure is the save's (500).
    let allowed = allowed.allowed_options();
    stop_on_failure(ports)?;
    let allowed = allowed.map_err(|_| internal(ports))?;
    let Some((_, group)) = allowed.into_iter().find(|(name, _)| *name == option_page) else {
        let message = helpers
            .translate(
                "<strong>Error:</strong> The %s options page is not in the allowed options list.",
            )
            .replacen("%s", &format!("<code>{}</code>", esc_html(&option_page)), 1);
        return die(ports, message, 500);
    };
    let options = if option_page == "options" {
        if ports.multisite
            && !ports
                .identity
                .can(Some(user), "manage_network_options", &[])
        {
            let message = helpers.translate(
                "Sorry, you are not allowed to modify unregistered settings for this site.",
            );
            return die(ports, message, 500);
        }
        match value_of(&values, "page_options") {
            Some(HookValue::Str(list)) => Some(list.split(',').map(str::to_owned).collect()),
            _ => None,
        }
    } else {
        Some(group)
    };

    // `options.php` never saves the `general` group (a core group, refused above): no timezone is asked for.
    let no_zones = Vec::new;
    let can_install_languages = || ports.identity.can(Some(user), "install_languages", &[]);
    let skipped = RefCell::new(Vec::new());
    let settings = OptionsPageSettings {
        errors: settings_errors.as_ref(),
        timezone_ids: &no_zones,
        can_install_languages: &can_install_languages,
        skipped: &skipped,
    };
    let errors = update_options_page(
        ports,
        &settings,
        &option_page,
        options.as_deref(),
        &mut values,
        OptionsPageArgs {
            unregistered,
            absent_unchanged: false,
        },
    )
    .map_err(|_| internal(ports))?;
    stop_on_failure(ports)?;
    let errors = HookValue::Array(
        errors
            .iter()
            .enumerate()
            .map(|(at, e)| (Key::Int(at as i64), settings_error_value(e)))
            .collect(),
    );
    helpers.set_transient("settings_errors", errors, 30);
    stop_on_failure(ports)?;

    // Redirect back to the settings page that was submitted.
    let referer = helpers.wp_get_referer();
    stop_on_failure(ports)?;
    let goback = helpers.add_query_arg(
        "settings-updated",
        "true",
        referer.as_deref().unwrap_or("options.php"),
    );
    stop_on_failure(ports)?;
    answer(
        ports,
        ScreenOutcome::Redirect {
            location: goback,
            status: 302,
        },
        &[],
    )
}

/// `check_admin_referer( $action )` as `options.php` calls it, in Rust: a plugin's own pluggable `check_admin_referer()`
/// is not called here (its `check_admin_referer` action still fires). `$_REQUEST['_wpnonce']` verified through the nonces area, the
/// `check_admin_referer` action fired with the result, and `wp_nonce_ays()` (403) for a nonce that is not valid.
/// `Some` is the answer that ends the post.
fn check_admin_referer(
    ports: &ShellPorts,
    scope: &dyn ScreenScope,
    values: &[(String, HookValue)],
    form: &FormPost,
    action: &str,
) -> Result<Option<AdminReply>, AdminError> {
    let nonces = ports
        .nonces
        .as_ref()
        .ok_or_else(|| AdminError::Unavailable {
            area: "nonces".into(),
        })?;
    let nonce = match value_of(values, "_wpnonce") {
        Some(HookValue::Str(nonce)) => Some(nonce.clone()),
        Some(_) => None,
        None => form.query.get("_wpnonce").cloned(),
    };
    let result = nonce.and_then(|nonce| nonces.verify(&nonce, action));
    let fired = scope.do_action(
        "check_admin_referer",
        &[
            Value::from(action),
            result.map_or(Value::Bool(false), |tick| Value::Int(i64::from(tick))),
        ],
    );
    if let Err(why) = fired {
        return interrupted(ports, why).map(Some);
    }
    if result.is_some() {
        return Ok(None);
    }
    die(ports, nonce_ays(ports), 403).map(Some)
}

/// `wp_nonce_ays( $action )`'s message for any action but `log-out`.
fn nonce_ays(ports: &ShellPorts) -> String {
    let helpers = ports.helpers.as_ref();
    let mut html = helpers.translate("The link you followed has expired.");
    if let Some(referer) = helpers.wp_get_referer() {
        let back = helpers.remove_query_args(&["updated"], &referer);
        let back = helpers.validate_redirect(&helpers.sanitize_url(&back));
        html.push_str("</p><p>");
        html.push_str(&format!(
            "<a href=\"{}\">{}</a>",
            helpers.esc_url(&back),
            helpers.translate("Please try again.")
        ));
    }
    html
}

/// `wp-admin/admin-post.php`.
fn admin_post(
    ports: &ShellPorts,
    scope: &dyn ScreenScope,
    signed_in: bool,
    form: &FormPost,
) -> Result<AdminReply, AdminError> {
    if let Err(why) = admin_init(ports, scope) {
        return interrupted(ports, why);
    }
    let values = form_values(form);
    let action = request_text(ports, &values, form, "action")?;
    let base = if signed_in {
        "admin_post"
    } else {
        "admin_post_nopriv"
    };
    let hook = if action.is_empty() {
        base.to_owned()
    } else {
        let hook = format!("{base}_{action}");
        // If no action is registered, return a Bad Request response.
        if !ports.helpers.has_action(&hook) {
            stop_on_failure(ports)?;
            return die(ports, String::new(), 400);
        }
        hook
    };
    match scope.do_action(&hook, &[]) {
        Ok(_) => Ok(no_content()),
        Err(why) => interrupted(ports, why),
    }
}

/// `array( 'setting' => …, 'code' => …, 'message' => …, 'type' => … )`, as `add_settings_error()` stores `e`.
fn settings_error_value(e: &SettingsError) -> HookValue {
    let entry = |key: &str, value: &str| (Key::Str(key.into()), HookValue::Str(value.to_owned()));
    HookValue::Array(vec![
        entry("setting", &e.setting),
        entry("code", &e.code),
        entry("message", &e.message),
        entry("type", &e.kind),
    ])
}

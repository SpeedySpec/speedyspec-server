//! The Welcome panel (`_wp_admin_dashboard_welcome()`, [`welcome`]) and the admin email reminder
//! (`_wp_admin_dashboard_remind_later()`, [`remind_later`]), built in the entered Dashboard screen.
//!
//! The `welcome` argument is written to `show_welcome_panel` with `update_user_meta()` on a `GET`, as the reference
//! does (R7), with no write bracket: the reference wraps neither part in `_wp_admin_rest_write()` or
//! `_wp_admin_without_posted_body()`.
//!
//! Pattern: Transaction Script (one per reference function).

use speedyspec_admin_content::{ContentPorts, php_int};
use speedyspec_admin_contracts::{AdminError, ScreenScope};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_dashboard_contracts::DashboardSetup;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, MetadataError, ObjectId};

use crate::dashboard::{part_failed, query_flag};
use crate::text::dashboard_path;

/// The user meta the Welcome panel's state is kept in.
const SHOW_WELCOME_PANEL: &str = "show_welcome_panel";

/// `3 * DAY_IN_SECONDS`.
const REMIND_INTERVAL: i64 = 3 * 86_400;

/// `MINUTE_IN_SECONDS`.
const MINUTE: i64 = 60;

/// `has_action( 'welcome_panel' ) && current_user_can( 'edit_theme_options' )`: whether the Dashboard has a Welcome
/// panel.
pub(crate) fn has_welcome_panel(p: &ContentPorts, user: u64) -> bool {
    p.helpers.has_other_callbacks("welcome_panel", &[])
        && p.identity.can(Some(user), "edit_theme_options", &[])
}

fn user_meta_type() -> MetaType {
    MetaType::new("user").expect("the user meta type has a name")
}

/// A metadata failure as the reference meets it: a hook that failed ends the part; a database failure is hidden, as
/// `$wpdb` hides it (`Ok`).
fn hidden_db_failure(error: MetadataError) -> Result<(), AdminError> {
    match error {
        MetadataError::Db(_) => Ok(()),
        MetadataError::Hook(_) | MetadataError::Cache(_) => Err(part_failed()),
    }
}

/// `(int) get_user_meta( $user, 'show_welcome_panel', true )`.
pub(crate) fn welcome_option(p: &ContentPorts, user: u64) -> Result<i64, AdminError> {
    match p.meta.get(
        &user_meta_type(),
        ObjectId(user),
        Some(&MetaKey::from(SHOW_WELCOME_PANEL)),
        true,
    ) {
        Ok(value) => Ok(meta_int(&value)),
        // `get_metadata()` answers `''` when the read failed.
        Err(error) => hidden_db_failure(error).map(|()| 0),
    }
}

/// `(int) $value` of a stored meta value.
fn meta_int(value: &PhpValue) -> i64 {
    match value {
        PhpValue::Bool(b) => i64::from(*b),
        PhpValue::Int(i) => *i,
        PhpValue::Float(f) => php_int(&Value::Float(*f)),
        PhpValue::Str(bytes) => php_int(&Value::from(String::from_utf8_lossy(bytes).as_ref())),
        PhpValue::Array(items) => i64::from(!items.is_empty()),
        _ => 0,
    }
}

/// `wp_get_current_user()->user_email !== get_option( 'admin_email' )`: strict, so an option that is not a string
/// never matches.
pub(crate) fn not_admin_email(p: &ContentPorts, user: u64) -> Result<bool, AdminError> {
    let email = p.helpers.user_email(user);
    let option = p
        .options
        .get_option("admin_email", None)
        .map_err(|_| part_failed())?;
    Ok(match &*option.read() {
        HookValue::Str(admin) => *admin != email,
        HookValue::Bytes(admin) => admin.as_slice() != email.as_bytes(),
        _ => true,
    })
}

/// `_wp_admin_dashboard_welcome( $screen, $query )` for `user` on screen `screen`: `None` without a panel. On the site
/// Dashboard, a `welcome` argument (`! empty()`: 1, else 0) is written to `show_welcome_panel` when the screen shows
/// its Screen Options, as the classic screen handles it while it renders them. `visible` follows the classic rule (0
/// hides; 2, a multisite site's owner, shows only to the user whose email is `admin_email`); `html` is what every
/// `welcome_panel` callback prints, core's included, only when a callback besides `wp_welcome_panel()` is hooked
/// (`""` when they print nothing).
pub fn welcome(
    p: &ContentPorts,
    dashboard: &dyn DashboardSetup,
    scope: &dyn ScreenScope,
    user: u64,
    screen: &str,
    query: &Value,
) -> Result<Option<Value>, AdminError> {
    if !has_welcome_panel(p, user) {
        return Ok(None);
    }

    if screen == "dashboard"
        && let Some(show) = query_flag(query, "welcome")
        && dashboard.show_screen_options().map_err(|_| part_failed())?
        && let Err(error) = p.meta.update(
            &user_meta_type(),
            ObjectId(user),
            &MetaKey::from(SHOW_WELCOME_PANEL),
            PhpValue::Int(i64::from(show)),
            None,
        )
    {
        hidden_db_failure(error)?;
    }

    let option = welcome_option(p, user)?;
    // 0 = hide, 1 = toggled to show or single site creator, 2 = multisite site owner.
    let hide = option == 0 || (option == 2 && not_admin_email(p, user)?);

    let version = p.helpers.wp_get_wp_version();
    let display_version = version.split('-').next().unwrap_or_default().to_owned();

    let html = if p
        .helpers
        .has_other_callbacks("welcome_panel", &["wp_welcome_panel"])
    {
        let captured = scope.capture_action("welcome_panel", &[], &[]);
        Value::from(captured.iter().map(|c| c.html.as_str()).collect::<String>())
    } else {
        Value::Null
    };

    let is_block_theme = p.helpers.is_block_theme();
    let can_customize = p.identity.can(Some(user), "customize", &[]);
    let customize_url = dashboard_path(p.helpers.as_ref(), p.multisite, &p.helpers.customize_url());

    Ok(Some(Value::map([
        ("visible", Value::Bool(!hide)),
        ("displayVersion", Value::from(display_version)),
        ("isBlockTheme", Value::Bool(is_block_theme)),
        ("canCustomize", Value::Bool(can_customize)),
        ("customizeUrl", Value::from(customize_url)),
        ("html", html),
    ])))
}

/// `(int) get_option( $name )`.
fn option_int(p: &ContentPorts, name: &str) -> Result<i64, AdminError> {
    let value = p
        .options
        .get_option(name, None)
        .map_err(|_| part_failed())?;
    Ok(match &*value.read() {
        HookValue::Null => 0,
        HookValue::Bool(b) => i64::from(*b),
        HookValue::Int(i) => *i,
        HookValue::Float(f) => php_int(&Value::Float(*f)),
        HookValue::Str(s) => php_int(&Value::from(s.as_str())),
        HookValue::Bytes(b) => php_int(&Value::from(String::from_utf8_lossy(b).as_ref())),
        HookValue::Array(items) => i64::from(!items.is_empty()),
        // An object cast to int warns and answers 1.
        HookValue::Opaque(_) => 1,
    })
}

/// `_wp_admin_dashboard_remind_later( $query )`: with a non-empty `admin_email_remind_later`, within a minute of
/// postponing the admin email check (`admin_email_lifespan` less the `admin_email_remind_interval`), the notice
/// naming when the check reappears; `None` otherwise.
pub fn remind_later(p: &ContentPorts, query: &Value) -> Result<Option<Value>, AdminError> {
    if query_flag(query, "admin_email_remind_later") != Some(true) {
        return Ok(None);
    }

    let interval = p
        .hooks
        .apply_filters(
            "admin_email_remind_interval",
            &[Value::Int(REMIND_INTERVAL)],
        )
        .map_err(|_| part_failed())?;
    let interval = php_int(&interval);
    let postponed = option_int(p, "admin_email_lifespan")?;

    // How many seconds it's been since the reminder was postponed.
    let passed = p
        .helpers
        .now()
        .wrapping_sub(postponed.wrapping_sub(interval));
    if passed >= MINUTE {
        return Ok(None);
    }

    let format = p
        .helpers
        .translate("The admin email verification page will reappear after %s.");
    let diff = p
        .helpers
        .human_time_diff(p.helpers.now().wrapping_add(interval));
    // A format a gettext filter may rewrite: PHP's `sprintf()`.
    let message = p.helpers.sprintf(&format, &[Value::from(diff)]);
    Ok(Some(Value::map([("message", Value::from(message))])))
}

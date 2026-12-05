//! Where a sign-in lands (`wp_admin_sign_in_destination()`, `admin/sign-in.php`), as wp-login.php decides it: the
//! `login_redirect` filter, then the administration email verification when it is due, then the default targets for
//! the admin itself, through `wp_admin_redirect_target()`.

use speedyspec_admin::{redirect_target, safe_admin_path};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::UserId;

use crate::errors::failed;
use crate::value::php_int;
use crate::{ShellFailure, ShellPorts};

/// `DAY_IN_SECONDS`.
pub const DAY_IN_SECONDS: i64 = 86_400;
/// `MONTH_IN_SECONDS`.
pub const MONTH_IN_SECONDS: i64 = 30 * DAY_IN_SECONDS;

/// `wp_admin_sign_in_destination( $user, $requested, $site_id )`: `{redirect, location, verifyAdminEmail}`. A
/// `login_redirect` or `admin_email_check_interval` callback that throws or dies fails it.
pub fn sign_in_destination(
    ports: &ShellPorts,
    user: UserId,
    requested: &str,
    site: i64,
) -> Result<Value, AdminError> {
    let site = sign_in_site(ports, site);
    if let (Some(site), Some(sites)) = (site, &ports.sites) {
        sites.switch_to(site);
    }
    let next = decide(ports, user, requested).map_err(|f| failed(ports, f));
    if let (Some(_), Some(sites)) = (site, &ports.sites) {
        sites.restore();
    }
    next
}

fn decide(ports: &ShellPorts, user: UserId, requested: &str) -> Result<Value, ShellFailure> {
    let helpers = &ports.helpers;
    let redirect_to = match safe_admin_path(requested) {
        Some(path) => helpers.admin_url_to(&path),
        None => requested.to_owned(),
    };
    let filtered = ports.hooks.apply_filters_with_user(
        "login_redirect",
        &[Value::from(redirect_to), Value::from(requested)],
        user,
    )?;
    // A callback that gives no address gives the admin, as wp_safe_redirect() would fall back to it.
    let mut redirect_to = match filtered {
        Value::String(s) => s,
        _ => String::new(),
    };
    let verification = if admin_email_due(ports, user)? {
        helpers.admin_email_verification(&redirect_to)
    } else {
        Value::Null
    };
    if verification == Value::Null && requests_default(ports, &redirect_to) {
        redirect_to = default_target(ports, user, redirect_to);
    }
    let target = redirect_target(&redirect_to, &helpers.admin_url(), helpers.as_ref());
    let Value::Map(mut next) = target.to_value() else {
        unreachable!("a redirect target is a map");
    };
    next.insert("verifyAdminEmail".to_owned(), verification);
    Ok(Value::Map(next))
}

/// `_wp_admin_sign_in_site()`: the network site to decide on, when it is not the current one.
fn sign_in_site(ports: &ShellPorts, site: i64) -> Option<u64> {
    let site = u64::try_from(site).ok().filter(|s| *s > 0)?;
    if !ports.multisite {
        return None;
    }
    let current = ports.user_sites.as_ref()?.current_blog_id().ok()?;
    let sites = ports.sites.as_ref()?;
    (current != site && sites.site(site).is_some()).then_some(site)
}

/// `_wp_admin_sign_in_requests_default()`: an empty target, `wp-admin/`, or `admin_url()`.
fn requests_default(ports: &ShellPorts, redirect_to: &str) -> bool {
    redirect_to.is_empty()
        || redirect_to == "0"
        || redirect_to == "wp-admin/"
        || redirect_to == ports.helpers.admin_url()
}

/// `_wp_admin_sign_in_default_target()`.
fn default_target(ports: &ShellPorts, user: UserId, redirect_to: String) -> String {
    let helpers = &ports.helpers;
    let can = |cap: &str| can(ports, user, cap);
    let super_admin = ports
        .capabilities
        .as_ref()
        .is_some_and(|c| c.is_super_admin(&PhpValue::Int(user.0)).unwrap_or(false));
    if ports.multisite && !helpers.has_active_blog(user) && !super_admin {
        return helpers.user_admin_url();
    }
    if ports.multisite && !can("read") {
        return helpers.dashboard_url(user);
    }
    if !can("edit_posts") {
        return if can("read") {
            helpers.admin_url_to("profile.php")
        } else {
            helpers.home_url("")
        };
    }
    redirect_to
}

fn can(ports: &ShellPorts, user: UserId, cap: &str) -> bool {
    u64::try_from(user.0)
        .ok()
        .filter(|u| *u > 0)
        .is_some_and(|u| ports.identity.can(Some(u), cap, &[]))
}

/// `wp_admin_admin_email_due( $user )`: the user may manage options, `admin_email_check_interval` is above zero, and
/// `admin_email_lifespan` has passed.
pub fn admin_email_due(ports: &ShellPorts, user: UserId) -> Result<bool, ShellFailure> {
    if !can(ports, user, "manage_options") {
        return Ok(false);
    }
    let lifespan = ports
        .options
        .get_option("admin_email_lifespan", None)
        .map(|v| crate::value::hook_int(&v))
        .unwrap_or(0);
    let interval = php_int(&ports.hooks.apply_filters(
        "admin_email_check_interval",
        &[Value::Int(6 * MONTH_IN_SECONDS)],
    )?);
    Ok(interval > 0 && ports.helpers.now() > lifespan)
}

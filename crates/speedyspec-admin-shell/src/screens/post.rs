//! `POST ss-admin-api/v1/screens/{page}` (operation `ss-admin-api/screens-post`): a form a classic plugin page printed,
//! posted (Ruling R2). The body is the form, `application/x-www-form-urlencoded`; query argument `action_url` is the
//! form's `action` as the page printed it (empty for the page itself). The action URL picks the [`PostTarget`]: the
//! page (`admin.php?page={page}`, or the page's own URL), `options.php` or `admin-post.php`, under the admin's URL
//! (`admin_url()`, which an admin base moves) or the site's own `wp-admin/` (where `admin_url( 'admin-post.php' )`
//! stays); any other is 400 `ss_admin_invalid_action`.
//!
//! The form's nonce is checked by the plugin's own `check_admin_referer()` (or `options.php`'s), which needs the nonces
//! area: while it is not bound, the post answers 501 (`nonces`) before anything runs, so a plugin's check never passes
//! by default.
//!
//! Pattern: Strategy (the target).

use std::collections::BTreeMap;

use speedyspec_admin::{absolute_redirect_url, parse_query};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, FormPost, PlainRouteHandler};
use speedyspec_operation_contracts::Value;

use super::ScreenRun;
use super::render::{classic_query, page_param};
use super::targets::{AdminPostTarget, OptionsTarget, PageTarget, PostTarget};
use crate::errors::{checked, error};
use crate::router::not_found;
use crate::session::caller;
use crate::settings::form_values::parse_form;
use crate::{PortsFactory, ShellPorts};

/// The query argument holding the form's action URL.
const ACTION_URL: &str = "action_url";

/// The handler of `ss-admin-api/screens-post`.
pub(crate) struct ScreensPost {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for ScreensPost {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = post_item(&ports, call);
        checked(&ports, answer)
    }
}

/// `POST screens/{page}`: the nonces area, the page, the target, then the target's post.
fn post_item(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    if ports.nonces.is_none() {
        return Err(AdminError::Unavailable {
            area: "nonces".into(),
        });
    }
    let page = page_param(call).ok_or_else(|| not_found(ports))?;
    let action_url = match call.query.get(ACTION_URL) {
        Some(Value::String(url)) => url.clone(),
        _ => String::new(),
    };
    let (target, query) = post_target(ports, &action_url, &page)?;
    let query = query.unwrap_or_else(|| {
        let mut query = classic_query(call);
        query.remove(ACTION_URL);
        query
    });
    let form = FormPost {
        fields: parse_form(&call.raw_body),
        query,
    };
    let user = caller(call).and_then(|user| u64::try_from(user.0).ok());
    let run = ScreenRun::new(ports, user);
    Ok(target.post(&run, &page, form))
}

/// A form's target, and its `$_GET` (`None`: the request's own query).
type Resolved = (Box<dyn PostTarget>, Option<BTreeMap<String, String>>);

/// The target of a form whose action is `action_url`, and its `$_GET` (`None`: the request's own query, for a form
/// with no action, which posts to the page it is on).
fn post_target(ports: &ShellPorts, action_url: &str, page: &str) -> Result<Resolved, AdminError> {
    if action_url.trim().is_empty() {
        return Ok((Box::new(PageTarget), None));
    }
    let invalid = || {
        error(
            "ss_admin_invalid_action",
            ports
                .helpers
                .translate("The form does not post to a page of this site's admin."),
            400,
        )
    };
    let admin = ports.helpers.admin_url();
    let absolute = absolute_redirect_url(action_url, &admin).ok_or_else(invalid)?;
    // Under the admin (`admin_url()`, the static admin's base when `X-SS-Admin-Base` moved it), or under the site's
    // own `wp-admin/`: the endpoints only WordPress serves (`admin_url( 'admin-post.php' )`) stay there whatever the
    // base, so a form printed with them posts there.
    let site = ports.helpers.site_url();
    let site_admin = site
        .contains("://")
        .then(|| format!("{}/wp-admin/", site.trim_end_matches('/')));
    let rest = [Some(admin.as_str()), site_admin.as_deref()]
        .into_iter()
        .flatten()
        .filter(|prefix| !prefix.is_empty())
        .find_map(|prefix| without_scheme(&absolute).strip_prefix(without_scheme(prefix)))
        .ok_or_else(invalid)?;
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (file, query) = rest.split_once('?').unwrap_or((rest, ""));
    let query: BTreeMap<String, String> = parse_query(query)
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect();
    let target: Box<dyn PostTarget> = match file {
        "options.php" => Box::new(OptionsTarget),
        "admin-post.php" => Box::new(AdminPostTarget),
        // The page's own URL: a file of the site admin with the page in its query.
        file if file.ends_with(".php")
            && !file.contains('/')
            && query.get("page").map(String::as_str) == Some(page) =>
        {
            Box::new(PageTarget)
        }
        _ => return Err(invalid()),
    };
    Ok((target, Some(query)))
}

/// `url` without its `http://` or `https://` (any case), as `wp_admin_redirect_target()` compares URLs with the admin's.
fn without_scheme(url: &str) -> &str {
    for scheme in ["https://", "http://"] {
        if url.len() >= scheme.len() && url[..scheme.len()].eq_ignore_ascii_case(scheme) {
            return &url[scheme.len()..];
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheme_dropped_in_any_case() {
        assert_eq!(
            without_scheme("HTTPS://site.test/wp-admin/"),
            "site.test/wp-admin/"
        );
        assert_eq!(without_scheme("http://site.test/"), "site.test/");
        assert_eq!(without_scheme("//site.test/"), "//site.test/");
    }
}

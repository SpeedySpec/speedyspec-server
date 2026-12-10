//! The Browser and PHP nags' data: `_wp_admin_dashboard_browser_nag()` ([`browser_nag`]) and
//! `_wp_admin_dashboard_php_nag()` ([`php_nag`]). The checks themselves (`wp_check_browser_version()`,
//! `wp_check_php_version()` and the Update PHP URLs, HTTP and their transients) are `HappyChecks`'; unbound, both
//! widgets are unavailable as `dashboard` (D7).
//!
//! Pattern: Transaction Script (one per reference function).

use speedyspec_admin_content::ContentPorts;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::ClassicCall;

use super::{AREA, WidgetOutcome};

/// Browse Happy, linked from the nag.
const BROWSE_HAPPY: &str = "https://browsehappy.com/";

/// `_wp_admin_dashboard_browser_nag()` for the browser `user_agent` names (the request's `User-Agent`, `""` when it
/// has none): `{message, name, updateUrl, image, browseHappyUrl, html}`. `message` is `ie` (Internet Explorer),
/// `insecure` or `outdated`, `null` without browser data; `image` the HTTPS one over HTTPS when there is one, `null`
/// without an image; `browseHappyUrl` in the user's locale unless it is `en_US`; `html` what the classic nag prints,
/// only when a plugin filters `browse-happy-notice` (`""` when the nag failed).
pub fn browser_nag(p: &ContentPorts, user_agent: &str) -> WidgetOutcome {
    let Some(checks) = p.happy_checks.as_ref() else {
        return WidgetOutcome::Unavailable(AREA);
    };
    let h = p.helpers.as_ref();
    let response = checks.browser(user_agent);

    let mut message = Value::Null;
    let mut name = String::new();
    let mut update_url = String::new();
    let mut image = Value::Null;
    let mut browse_happy = String::new();
    if let Some(response) = response {
        message = Value::from(if response.is_ie {
            "ie"
        } else if response.insecure {
            "insecure"
        } else {
            "outdated"
        });
        name = response.name;
        update_url = response.update_url;
        if !response.img_src.is_empty() {
            image = Value::from(if h.is_ssl() && !response.img_src_ssl.is_empty() {
                response.img_src_ssl
            } else {
                response.img_src
            });
        }
        let locale = h.user_locale();
        browse_happy = if locale == "en_US" {
            BROWSE_HAPPY.to_owned()
        } else {
            h.add_query_arg(&[("locale".to_owned(), locale)], BROWSE_HAPPY)
        };
    }

    let mut html = Value::Null;
    if h.has_other_callbacks("browse-happy-notice", &[]) {
        let Some(dashboard) = p.dashboard.as_ref() else {
            // The Dashboard's data is built only with the setup bound (D2).
            return WidgetOutcome::Unavailable(AREA);
        };
        // `wp_admin_capture_callback()`: a nag that failed prints nothing.
        html = Value::from(
            dashboard
                .classic_html(ClassicCall::BrowserNag)
                .unwrap_or_default(),
        );
    }

    WidgetOutcome::Data(Value::map([
        ("message", message),
        ("name", Value::from(name)),
        ("updateUrl", Value::from(update_url)),
        ("image", image),
        ("browseHappyUrl", Value::from(browse_happy)),
        ("html", html),
    ]))
}

/// `_wp_admin_dashboard_php_nag()`: `{message, phpVersion, recommendedVersion, updateUrl, defaultUpdateUrl,
/// directUpdateUrl}`. The check runs first, then the URLs are read, as the reference. `message` is
/// `insecure-future` or `insecure` when the version is known to be insecure, else `future` or `outdated`, by whether
/// it is lower than a future release's minimum; `null` without PHP version data. `defaultUpdateUrl` only when the host
/// changed the URL (an annotation is shown); `directUpdateUrl` and `recommendedVersion` only when set.
pub fn php_nag(p: &ContentPorts) -> WidgetOutcome {
    let Some(checks) = p.happy_checks.as_ref() else {
        return WidgetOutcome::Unavailable(AREA);
    };
    let response = checks.php();
    let urls = checks.php_update_urls();

    let non_empty = |text: String| {
        if text.is_empty() {
            Value::Null
        } else {
            Value::from(text)
        }
    };
    let default_url = if urls.annotation.is_empty() {
        Value::Null
    } else {
        Value::from(urls.default_url)
    };

    let (message, recommended) = match response {
        None => (Value::Null, Value::Null),
        Some(response) => {
            let future = response.is_lower_than_future_minimum;
            let message = if response.is_secure == Some(false) {
                if future {
                    "insecure-future"
                } else {
                    "insecure"
                }
            } else if future {
                "future"
            } else {
                "outdated"
            };
            (
                Value::from(message),
                non_empty(response.recommended_version),
            )
        }
    };

    WidgetOutcome::Data(Value::map([
        ("message", message),
        ("phpVersion", Value::from(urls.php_version)),
        ("recommendedVersion", recommended),
        ("updateUrl", Value::from(urls.update_url)),
        ("defaultUpdateUrl", default_url),
        ("directUpdateUrl", non_empty(urls.direct_url)),
    ]))
}

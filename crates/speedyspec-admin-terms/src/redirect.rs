//! Where the term screens return to and redirect: `wp_admin_term_referer()`, the controller's `referer()` and
//! `wp_admin_term_redirect()`. A redirect target is made with `speedyspec_admin::redirect_target` over
//! `speedyspec_admin_content::TextRedirects`.

use speedyspec_admin::text::{rawurlencode, rest_referer};
use speedyspec_admin_content::{ContentPorts, HookArg, php_string};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;

use crate::errors::hook_failed;

/// `wp_admin_term_referer( $referer )`: without the form's referer and nonce, the error, the message and the page.
pub fn term_referer(p: &ContentPorts, referer: &str) -> String {
    p.helpers.remove_query_arg(
        &["_wp_http_referer", "_wpnonce", "error", "message", "paged"],
        referer,
    )
}

/// The controller's `referer( $referer, $taxonomy )`: the referer cleaned ([`term_referer`]), then made a URL of the
/// admin (`_wp_admin_rest_referer()`); empty or refused, the taxonomy's list.
pub fn referer(p: &ContentPorts, referer: &str, taxonomy: &str) -> String {
    let fallback = p.helpers.admin_url(&format!(
        "edit-tags.php?taxonomy={}",
        rawurlencode(taxonomy)
    ));
    rest_referer(p.helpers.as_ref(), &term_referer(p, referer), &fallback)
}

/// `wp_admin_term_redirect( $location, $pagenum, $tax )`: `paged` set after the first page, removed on the first,
/// then `redirect_term_location` with the location and the `WP_Taxonomy`. A filter that fails answers as plugin
/// code's failure; one that gives what PHP's `string` return type refuses (`null`, an array) as a throw.
pub fn term_redirect(
    p: &ContentPorts,
    location: &str,
    pagenum: u64,
    taxonomy: &str,
) -> Result<String, AdminError> {
    let mut location = location.to_owned();
    if pagenum > 1 {
        location = p
            .helpers
            .add_query_arg(&[("paged".to_owned(), pagenum.to_string())], &location);
    }
    if pagenum == 1 {
        location = p.helpers.remove_query_arg(&["paged"], &location);
    }
    let filtered = p
        .helpers
        .apply_filters_with(
            "redirect_term_location",
            &[
                HookArg::Value(Value::from(location.as_str())),
                HookArg::Taxonomy(taxonomy.to_owned()),
            ],
        )
        .map_err(|f| hook_failed(p, f))?;
    match filtered {
        Value::Null | Value::List(_) | Value::Map(_) => Err(hook_failed(
            p,
            ShellFailure::Thrown {
                detail: "wp_admin_term_redirect(): return value must be of type string".to_owned(),
            },
        )),
        other => Ok(php_string(&other)),
    }
}

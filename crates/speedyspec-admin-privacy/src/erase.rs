//! `POST ss-admin-api/v1/privacy/requests/{id}/erase` (`ss-admin-api/privacy-erase`; `erase_item()`): one page of an
//! eraser, as `wp_ajax_wp_privacy_erase_personal_data()` runs it ([`erase_page`]), answered normalised as
//! `wp_admin_privacy_rest_erase_page()` does (see [`crate::steps`]).

use speedyspec_admin::text::sprintf;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::RequestType;

use crate::errors::write_failed;
use crate::steps::{Halt, plugin_failed, refused, step_request};
use crate::{PhpAnswer, PrivacyPorts, RegisteredCallback, Registration};

/// The registration filter.
pub(crate) const ERASERS: &str = "wp_privacy_personal_data_erasers";
/// The page filter, to which admin-filters.php attaches core's `wp_privacy_process_personal_data_erasure_page()`.
pub(crate) const ERASURE_PAGE: &str = "wp_privacy_personal_data_erasure_page";

/// `wp_admin_privacy_erase_page( $request_id, $eraser_index, $page )`, after the route's checks: the request, the
/// registered erasers, the index and page checks, the eraser's callback and the checks of its answer, each refused
/// with classic's text; then {@see 'wp_privacy_personal_data_erasure_page'} with its six arguments. No eraser gives
/// core's empty page.
///
/// The reference does not check that the registration filter answered an array: `count()` of anything else throws
/// a `TypeError`, which `_wp_admin_rest_write()` answers `privacy_write_failed`; so does this.
pub(crate) fn erase_page(
    p: &PrivacyPorts,
    id: u64,
    eraser_index: i64,
    page: i64,
) -> Result<Value, Halt> {
    let request = step_request(p, id, RequestType::Erase)?;
    let email = request.email;
    let t = |text: &str| p.helpers.translate(text);

    let erasers = p
        .privacy_helpers
        .registrations(ERASERS, "eraser_friendly_name")
        .map_err(|f| plugin_failed(p, f))?
        .ok_or_else(|| Halt::Failed(write_failed(p)))?;

    let (response, eraser_key) = if erasers.is_empty() {
        // No erasers, so we're done.
        (
            Value::map([
                ("items_removed", Value::Bool(false)),
                ("items_retained", Value::Bool(false)),
                ("messages", Value::List(Vec::new())),
                ("done", Value::Bool(true)),
            ]),
            Value::from(""),
        )
    } else {
        if eraser_index < 1 {
            return Err(refused(t("Eraser index cannot be less than one.")));
        }
        if eraser_index as u64 > erasers.len() as u64 {
            return Err(refused(t("Eraser index is out of range.")));
        }
        if page < 1 {
            return Err(refused(t("Page index cannot be less than one.")));
        }
        let index = (eraser_index - 1) as usize;
        let number = eraser_index.to_string();
        let (key, friendly_name, callback) = match &erasers[index] {
            Registration::NotArray { .. } => {
                return Err(refused(sprintf(
                    &t("Expected an array describing the eraser at index %d."),
                    &[&number],
                )));
            }
            Registration::Entry {
                key,
                friendly_name,
                callback,
            } => (key.clone(), friendly_name.clone(), *callback),
        };
        let Some(friendly_name) = friendly_name else {
            return Err(refused(sprintf(
                &t("Eraser array at index %d does not include a friendly name."),
                &[&number],
            )));
        };
        let name = p.privacy_helpers.esc_html(&friendly_name);
        let named = |text: &str| refused(sprintf(&t(text), &[&name, &number]));
        match callback {
            RegisteredCallback::Missing => {
                return Err(named("Eraser does not include a callback: %s."));
            }
            RegisteredCallback::NotCallable => {
                return Err(named("Eraser callback is not valid: %s."));
            }
            RegisteredCallback::Callable => {}
        }
        let response = match p
            .privacy_helpers
            .call_registered(index, &email, page)
            .map_err(|f| plugin_failed(p, f))?
        {
            PhpAnswer::WpError(text) => return Err(refused(text)),
            PhpAnswer::Value(response) => response,
        };
        let fields = match &response {
            Value::Map(fields) => Some(fields),
            // An array without keys (a list) has none of the keys checked next.
            Value::List(_) => None,
            _ => {
                return Err(named(
                    "Did not receive array from %1$s eraser (index %2$d).",
                ));
            }
        };
        let has = |key: &str| fields.is_some_and(|f| f.contains_key(key));
        for (key, text) in [
            (
                "items_removed",
                "Expected items_removed key in response array from %1$s eraser (index %2$d).",
            ),
            (
                "items_retained",
                "Expected items_retained key in response array from %1$s eraser (index %2$d).",
            ),
            (
                "messages",
                "Expected messages key in response array from %1$s eraser (index %2$d).",
            ),
        ] {
            if !has(key) {
                return Err(named(text));
            }
        }
        if !matches!(
            fields.and_then(|f| f.get("messages")),
            Some(Value::List(_) | Value::Map(_))
        ) {
            return Err(named(
                "Expected messages key to reference an array in response array from %1$s eraser (index %2$d).",
            ));
        }
        if !has("done") {
            return Err(named(
                "Expected done flag in response array from %1$s eraser (index %2$d).",
            ));
        }
        (response, key)
    };

    match p
        .privacy_helpers
        .filter_step(
            ERASURE_PAGE,
            &[
                response,
                Value::Int(eraser_index),
                Value::from(email.as_str()),
                Value::Int(page),
                Value::Int(id as i64),
                eraser_key,
            ],
        )
        .map_err(|f| plugin_failed(p, f))?
    {
        PhpAnswer::WpError(text) => Err(refused(text)),
        PhpAnswer::Value(response) => Ok(response),
    }
}

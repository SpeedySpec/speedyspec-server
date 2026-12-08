//! `POST ss-admin-api/v1/privacy/requests/{id}/export` (`ss-admin-api/privacy-export`; `export_item()`): one page of
//! an exporter, as `wp_ajax_wp_privacy_export_personal_data()` runs it ([`export_page`]), answered as
//! `wp_admin_privacy_rest_export_page()` does (see [`crate::steps`]).

use speedyspec_admin::text::sprintf;
use speedyspec_admin_shell::area::php_strval;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::RequestType;

use crate::steps::{Halt, plugin_failed, refused, step_request};
use crate::{PhpAnswer, PrivacyPorts, RegisteredCallback, Registration};

/// The registration filter.
pub(crate) const EXPORTERS: &str = "wp_privacy_personal_data_exporters";
/// The page filter, to which admin-filters.php attaches core's `wp_privacy_process_personal_data_export_page()`.
pub(crate) const EXPORT_PAGE: &str = "wp_privacy_personal_data_export_page";

/// `wp_admin_privacy_export_page( $request_id, $exporter_index, $page, $send_as_email )`, after the route's checks:
/// the request (`_wp_admin_privacy_step_request()`), the registered exporters, the index and page checks, the
/// exporter's callback and the checks of its answer, each refused with classic's text; then
/// {@see 'wp_privacy_personal_data_export_page'} with its seven arguments. No exporter gives core's empty page.
pub(crate) fn export_page(
    p: &PrivacyPorts,
    id: u64,
    exporter_index: i64,
    page: i64,
    send_as_email: bool,
) -> Result<Value, Halt> {
    let request = step_request(p, id, RequestType::Export)?;
    let email = request.email;
    let t = |text: &str| p.helpers.translate(text);

    let exporters = p
        .privacy_helpers
        .registrations(EXPORTERS, "exporter_friendly_name")
        .map_err(|f| plugin_failed(p, f))?;
    let Some(exporters) = exporters else {
        return Err(refused(t(
            "An exporter has improperly used the registration filter.",
        )));
    };

    let (response, exporter_key) = if exporters.is_empty() {
        // No exporters, so we're done.
        (
            Value::map([
                ("data", Value::List(Vec::new())),
                ("done", Value::Bool(true)),
            ]),
            Value::from(""),
        )
    } else {
        if exporter_index < 1 {
            return Err(refused(t("Exporter index cannot be negative.")));
        }
        if exporter_index as u64 > exporters.len() as u64 {
            return Err(refused(t("Exporter index is out of range.")));
        }
        if page < 1 {
            return Err(refused(t("Page index cannot be less than one.")));
        }
        let index = (exporter_index - 1) as usize;
        let (key, friendly_name, callback) = match &exporters[index] {
            Registration::NotArray { key } => {
                return Err(refused(sprintf(
                    &t("Expected an array describing the exporter at index %s."),
                    &[&key_text(key)],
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
                &t("Exporter array at index %s does not include a friendly name."),
                &[&key_text(&key)],
            )));
        };
        let name = p.privacy_helpers.esc_html(&friendly_name);
        let named = |text: &str| refused(sprintf(&t(text), &[&name]));
        match callback {
            RegisteredCallback::Missing => {
                return Err(named("Exporter does not include a callback: %s."));
            }
            RegisteredCallback::NotCallable => {
                return Err(named("Exporter callback is not a valid callback: %s."));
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
        let Value::Map(fields) = &response else {
            // A list cannot hold `data` and `done`.
            return Err(named(if matches!(response, Value::List(_)) {
                "Expected data in response array from exporter: %s."
            } else {
                "Expected response as an array from exporter: %s."
            }));
        };
        match fields.get("data") {
            None => return Err(named("Expected data in response array from exporter: %s.")),
            Some(Value::List(_) | Value::Map(_)) => {}
            Some(_) => {
                return Err(named(
                    "Expected data array in response array from exporter: %s.",
                ));
            }
        }
        if !fields.contains_key("done") {
            return Err(named(
                "Expected done (boolean) in response array from exporter: %s.",
            ));
        }
        (response, key)
    };

    match p
        .privacy_helpers
        .filter_step(
            EXPORT_PAGE,
            &[
                response,
                Value::Int(exporter_index),
                Value::from(email.as_str()),
                Value::Int(page),
                Value::Int(id as i64),
                Value::Bool(send_as_email),
                exporter_key,
            ],
        )
        .map_err(|f| plugin_failed(p, f))?
    {
        PhpAnswer::WpError(text) => Err(refused(text)),
        PhpAnswer::Value(response) => Ok(response),
    }
}

/// An array key as `%s` prints it.
pub(crate) fn key_text(key: &Value) -> String {
    php_strval(key).unwrap_or_default()
}

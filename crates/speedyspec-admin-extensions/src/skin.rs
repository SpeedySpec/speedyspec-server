//! The skin the admin hands the upgrader (`WP_Admin_REST_Upgrader_Skin`, `AD/class-wp-admin-rest-upgrader-skin.php`)
//! and the error an upgrader run answers (`wp_admin_package_error()`, `AD/package-actions.php:90`).
//!
//! The skin is a Strategy the [`Upgrader`](speedyspec_wp_upgrader_contracts::Upgrader) calls: it resolves the
//! filesystem credentials from the request (never from `$_POST`), records the Connection Information form when they
//! are needed, and keeps the upgrader's messages and errors as data, each without the request's secrets
//! ([`crate::redact`]).

use std::cell::RefCell;

use indexmap::IndexMap;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_filesystem_contracts::{FsContext, FsError, Resolved};
use speedyspec_wp_upgrader_contracts::{UpgraderError, UpgraderSkin};

use crate::credentials::{
    Answer, CredentialsForm, FormError, Submitted, php_empty, redact, resolve, route_form,
};
use crate::{ExtError, ExtensionPorts, KsesList};

/// The tags `Automatic_Upgrader_Skin::feedback()` keeps in a message.
const FEEDBACK_MARKUP: &[(&str, &[&str])] =
    &[("a", &["href"]), ("br", &[]), ("em", &[]), ("strong", &[])];

/// `WP_Admin_REST_Upgrader_Skin`: the upgrader's skin for a route.
///
/// - [`UpgraderSkin::request_credentials`] resolves the credentials the request submitted ([`resolve`]); when they
///   are needed and missing, or failed to connect, it records the route's form (`needed` = `true`) and answers `None`,
///   the `false` that stops the upgrade.
/// - [`UpgraderSkin::feedback`] and [`UpgraderSkin::error`] keep the upgrader's messages and errors, as
///   `WP_Ajax_Upgrader_Skin` keeps them, without the secrets of the request and the `FTP_*` constants.
/// - [`UpgraderSkin::hide_process_failed`] hides `folder_exists` for an upload without an overwrite.
///
/// It has no `Debug`: it holds the submitted secrets.
pub struct RestUpgraderSkin {
    ports: ExtensionPorts,
    submitted: Submitted,
    form_post: String,
    overwrite: String,
    upload: bool,
    api: Option<PhpValue>,
    heading_level: u8,
    /// `$this->options['context']`: the folder the last request for credentials named.
    context: RefCell<String>,
    messages: RefCell<Vec<String>>,
    errors: RefCell<Vec<UpgraderError>>,
    form: RefCell<Option<CredentialsForm>>,
    /// The last error the filesystem raised (`$wp_filesystem->errors`), redacted.
    fs_error: RefCell<Option<FsError>>,
    /// A failure met while resolving the credentials (an unbound filesystem, a hook that died): the run's answer.
    failure: RefCell<Option<ExtError>>,
}

impl RestUpgraderSkin {
    /// `new WP_Admin_REST_Upgrader_Skin( $credentials, $form_post, [ 'type' => $upload ? 'upload' : …, 'overwrite'
    /// => $overwrite ] )`, with `api` (`Theme_Installer_Skin::$api`, the WordPress.org data of a theme being
    /// installed) and the heading level of the form it may record (1 on the Plugins pages, else 2).
    pub fn new(
        p: &ExtensionPorts,
        submitted: Submitted,
        form_post: &str,
        overwrite: &str,
        upload: bool,
        api: Option<PhpValue>,
        heading_level: u8,
    ) -> Self {
        RestUpgraderSkin {
            ports: p.clone(),
            submitted,
            form_post: form_post.to_owned(),
            overwrite: overwrite.to_owned(),
            upload,
            api,
            heading_level,
            context: RefCell::new(String::new()),
            messages: RefCell::new(Vec::new()),
            errors: RefCell::new(Vec::new()),
            form: RefCell::new(None),
            fs_error: RefCell::new(None),
            failure: RefCell::new(None),
        }
    }

    /// The upgrader's feedback, redacted, in order (`get_upgrade_messages()`).
    pub fn messages(&self) -> Vec<String> {
        self.messages.borrow().clone()
    }

    /// Why the run stopped for its credentials, as an upload's install answers it: a failure met resolving them (an
    /// unbound filesystem answers `ss_admin_unavailable`), else the recorded form
    /// (`_wp_admin_credentials_required( $skin->get_credentials_form() )`, [`crate::credentials_required`]).
    pub(crate) fn credentials_error(&self) -> Option<ExtError> {
        if let Some(failure) = self.failure.borrow().clone() {
            return Some(failure);
        }
        let form = self.form.borrow().clone()?;
        Some(crate::credentials_required(&self.ports, form))
    }

    /// `$this->redact( $text )`: `text` without the request's secrets and the `FTP_*` ones.
    fn redact(&self, text: &str) -> String {
        let constants = self
            .ports
            .filesystem
            .as_ref()
            .map(|fs| fs.constants())
            .unwrap_or_default();
        redact(
            self.ports.helpers.as_ref(),
            text,
            &self.submitted,
            &constants,
        )
    }

    /// `_wp_admin_filesystem_credentials_route_form( $credentials, '', $error, $context, $relaxed )` with `needed`
    /// set ([`route_form`]).
    fn route_form(
        &self,
        error: Option<&FsError>,
        context: &str,
        relaxed: bool,
    ) -> Result<CredentialsForm, ExtError> {
        let error = error.map_or(FormError::None, |e| FormError::Fs(e.clone()));
        route_form(
            &self.ports,
            &self.submitted,
            &error,
            context,
            relaxed,
            self.heading_level,
        )
    }

    /// An error's line: `$message . ' ' . esc_html( strip_tags( $data ) )` when `data` is a non-empty string (PHP's
    /// truthiness), else the message.
    fn error_line(&self, message: &str, data: &PhpValue) -> String {
        let helpers = self.ports.helpers.as_ref();
        match data {
            PhpValue::Str(bytes) if !php_empty(&String::from_utf8_lossy(bytes)) => {
                let text = String::from_utf8_lossy(bytes);
                format!(
                    "{message} {}",
                    helpers.esc_html(&helpers.strip_all_tags(&text))
                )
            }
            _ => message.to_owned(),
        }
    }

    /// `WP_Ajax_Upgrader_Skin::get_error_messages()`: per code, its first message, with its last string datum (when
    /// not empty) stripped of tags and escaped; joined with `, `.
    fn error_messages(&self) -> String {
        let errors = self.errors.borrow();
        let mut codes: Vec<&str> = Vec::new();
        for error in errors.iter() {
            if !codes.contains(&error.code.as_str()) {
                codes.push(&error.code);
            }
        }
        codes
            .iter()
            .map(|code| {
                let of_code = || errors.iter().filter(|e| e.code == *code);
                let message = of_code().next().map_or("", |e| e.message.as_str());
                // WP_Error::add() keeps only non-empty data; get_error_data() gives the last.
                let datum = of_code().rfind(|e| !data_empty(&e.data));
                match datum {
                    Some(e) => self.error_line(message, &e.data),
                    None => message.to_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// PHP's `empty()` for a `WP_Error` datum.
fn data_empty(value: &PhpValue) -> bool {
    match value {
        PhpValue::Null => true,
        PhpValue::Bool(b) => !b,
        PhpValue::Int(i) => *i == 0,
        PhpValue::Float(f) => *f == 0.0,
        PhpValue::Str(bytes) => php_empty(&String::from_utf8_lossy(bytes)),
        PhpValue::Array(entries) => entries.is_empty(),
        _ => false,
    }
}

impl UpgraderSkin for RestUpgraderSkin {
    /// An empty `context` keeps the last one. The filesystem's `error` is redacted first; `None` stands for both
    /// `false` and `true` (the contract carries no bare `true`). A failure (an unbound filesystem, a hook that died)
    /// is kept for [`package_error`] and stops the upgrade.
    fn request_credentials(
        &self,
        error: Option<&FsError>,
        context: &str,
        relaxed: bool,
    ) -> Option<Resolved> {
        if !context.is_empty() {
            *self.context.borrow_mut() = context.to_owned();
        }
        let context = self.context.borrow().clone();
        let error = error.map(|e| FsError {
            code: e.code.clone(),
            message: self.redact(&e.message),
        });
        if let Some(error) = &error {
            *self.fs_error.borrow_mut() = Some(error.clone());
        }

        let answer = resolve(
            &self.ports,
            &self.submitted,
            &self.form_post,
            error.as_ref(),
            &FsContext::Path(context.clone()),
            relaxed,
        )
        .map_err(ExtError::from)
        .and_then(|answer| match answer {
            Answer::Resolved(resolved) => Ok(Some(resolved)),
            Answer::Incomplete(_) => {
                let form = self.route_form(error.as_ref(), &context, relaxed)?;
                *self.form.borrow_mut() = Some(form);
                Ok(None)
            }
        });
        match answer {
            Ok(resolved) => resolved,
            Err(failure) => {
                self.failure.borrow_mut().get_or_insert(failure);
                None
            }
        }
    }

    /// `Automatic_Upgrader_Skin::feedback()` (trimmed, basic markup only, an empty message dropped), redacted.
    ///
    /// The message is redacted before `wp_kses()` too, so markup around a secret cannot split it out of reach; a
    /// message that was only a secret is dropped where the reference keeps an empty line.
    fn feedback(&self, message: &str) {
        let helpers = self.ports.helpers.as_ref();
        let message = self.redact(message.trim());
        let message = helpers.kses(&message, &KsesList::Tags(FEEDBACK_MARKUP));
        if php_empty(&message) {
            return;
        }
        let message = self.redact(&message);
        self.messages.borrow_mut().push(message);
    }

    /// Kept with its message and a string datum redacted (`WP_Ajax_Upgrader_Skin::error()`), then given to
    /// [`UpgraderSkin::feedback`] as `WP_Upgrader_Skin::error()` gives it: the message, with the datum stripped of
    /// tags and escaped after a space when it is a non-empty string.
    fn error(&self, error: &UpgraderError) {
        let data = match &error.data {
            PhpValue::Str(bytes) => {
                PhpValue::Str(self.redact(&String::from_utf8_lossy(bytes)).into_bytes())
            }
            other => other.clone(),
        };
        let kept = UpgraderError {
            code: error.code.clone(),
            message: self.redact(&error.message),
            data,
        };
        let line = self.error_line(&kept.message, &kept.data);
        self.errors.borrow_mut().push(kept);
        self.feedback(&line);
    }

    fn overwrite(&self) -> &str {
        &self.overwrite
    }

    fn api(&self) -> Option<&PhpValue> {
        self.api.as_ref()
    }

    fn hide_process_failed(&self, error: &UpgraderError) -> bool {
        self.upload && self.overwrite.is_empty() && error.code == "folder_exists"
    }
}

/// What an upgrader run returned, as `wp_admin_package_error()` tells it apart. Its `Debug` prints an error's code
/// only: an upgrader's message may quote a path or a server's answer, so it is never printed unredacted.
#[derive(Clone, Copy)]
pub enum PackageResult<'a> {
    /// A `WP_Error`.
    Error(&'a UpgraderError),
    /// `null` or `false`: the filesystem could not be reached.
    NotConnected,
    /// Anything else.
    Ok,
}

impl std::fmt::Debug for PackageResult<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackageResult::Error(error) => f.debug_tuple("Error").field(&error.code).finish(),
            PackageResult::NotConnected => f.write_str("NotConnected"),
            PackageResult::Ok => f.write_str("Ok"),
        }
    }
}

/// `wp_admin_package_error( $skin, $result, $status )`: the error of an upgrader run, in the reference's order.
///
/// 1. A failure the skin met resolving the credentials (an unbound filesystem answers `ss_admin_unavailable`).
/// 2. A recorded form: `fs_credentials_required` (400) with `data.form`.
/// 3. The `result`'s error, then the skin's result (`skin_result`, `$skin->result`): its code and redacted message.
/// 4. The errors the skin collected: the first code, their messages joined, and no `errorCode`.
/// 5. [`PackageResult::NotConnected`]: `unable_to_connect_to_filesystem`, with the filesystem's error escaped and
///    redacted, or "Unable to connect to the filesystem. Please confirm your credentials.".
///
/// Each error's data is the Ajax handler's `status` array completed with `errorCode` and `errorMessage`, and
/// `status` 500 (400 for the form) unless the array has one. `None` when the run did not fail in these ways.
pub fn package_error(
    skin: &RestUpgraderSkin,
    result: PackageResult,
    skin_result: Option<&UpgraderError>,
    mut status: IndexMap<String, Value>,
) -> Option<ExtError> {
    let p = &skin.ports;
    if let Some(failure) = skin.failure.borrow().clone() {
        return Some(failure);
    }
    if let Some(form) = skin.form.borrow().clone() {
        let message = p.helpers.translate(
            "Unable to connect to the filesystem. Please confirm your credentials.",
            None,
        );
        status.insert("errorCode".into(), Value::from("fs_credentials_required"));
        status.insert("errorMessage".into(), Value::from(message.as_str()));
        status.entry("status".into()).or_insert(Value::Int(400));
        status.entry("form".into()).or_insert(form.to_value());
        return Some(ExtError::from_data(
            "fs_credentials_required",
            message,
            status,
        ));
    }

    let (code, message) = if let PackageResult::Error(error) = result {
        (error.code.clone(), skin.redact(&error.message))
    } else if let Some(error) = skin_result {
        (error.code.clone(), skin.redact(&error.message))
    } else if let Some(first) = skin.errors.borrow().first().map(|e| e.code.clone()) {
        // The messages were redacted as they were kept; the data appended to them is stripped of tags here, which
        // may join a secret again.
        let message = skin.redact(&skin.error_messages());
        status.insert("errorMessage".into(), Value::from(message.as_str()));
        status.entry("status".into()).or_insert(Value::Int(500));
        return Some(ExtError::from_data(&first, message, status));
    } else if let PackageResult::NotConnected = result {
        let fallback = p.helpers.translate(
            "Unable to connect to the filesystem. Please confirm your credentials.",
            None,
        );
        let message = match skin.fs_error.borrow().as_ref() {
            Some(error) => skin.redact(&p.helpers.esc_html(&error.message)),
            None => fallback,
        };
        ("unable_to_connect_to_filesystem".to_owned(), message)
    } else {
        return None;
    };

    status.insert("errorCode".into(), Value::from(code.as_str()));
    status.insert("errorMessage".into(), Value::from(message.as_str()));
    status.entry("status".into()).or_insert(Value::Int(500));
    Some(ExtError::from_data(&code, message, status))
}

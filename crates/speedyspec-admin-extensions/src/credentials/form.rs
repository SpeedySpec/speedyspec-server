//! The Connection Information form as data (`_wp_admin_filesystem_credentials_form_data()`,
//! `AD/filesystem-credentials.php:405`, as `_wp_admin_filesystem_credentials_route_form()` gives it to a route), and
//! `fs_credentials_required` (`_wp_admin_credentials_required()`).

use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_filesystem_contracts::{
    ConnectionType, FsConstants, FsContext, FsCredentials, FsError, FsMethod, Transports,
};

use super::resolve::{Merged, admin_error, context_path, merge, method_name};
use super::{Submitted, php_empty};
use crate::{ExtError, ExtensionPorts, KsesList, failed, redact, require};

/// `_wp_admin_inline_markup()`'s allowed tags.
const INLINE_MARKUP: &[(&str, &[&str])] = &[
    ("a", &["href"]),
    ("code", &[]),
    ("strong", &[]),
    ("em", &[]),
];

/// Whether the request failed to connect: the reference's `$error` (`false`, `true` or a `WP_Error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormError {
    /// `false`.
    None,
    /// `true`: classic's generic text.
    Generic,
    /// The error the filesystem raised; its message is shown escaped. Redact it ([`crate::redact`]) before.
    Fs(FsError),
}

/// The field titles of the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormLabels {
    pub username: String,
    pub password: String,
}

/// The Connection Information form a route answers (Value Object): whether it is needed, its texts, the connection
/// types offered, the values shown and the fields a `wp-config.php` constant locks. It never holds a password or a
/// private key: a locked password is `password_locked`, and the answer's `privateKey` is always `""`.
#[derive(Debug, Clone, PartialEq)]
pub struct CredentialsForm {
    pub needed: bool,
    pub heading: String,
    pub heading_level: u8,
    pub description: String,
    /// The connection error, inline markup, or `None`.
    pub error: Option<String>,
    /// The connection types, `(value, label)`, in order.
    pub types: Vec<(String, Value)>,
    pub connection_type: String,
    /// The host, with `:port` when it has one.
    pub hostname: String,
    pub username: String,
    /// The public key's path.
    pub public_key: String,
    pub labels: FormLabels,
    pub hostname_locked: bool,
    pub username_locked: bool,
    pub password_locked: bool,
    pub connection_type_locked: bool,
    pub public_key_locked: bool,
    pub private_key_locked: bool,
}

impl CredentialsForm {
    /// The form as the route answers it, its keys in the reference's order.
    pub fn to_value(&self) -> Value {
        let types = self
            .types
            .iter()
            .map(|(value, label)| {
                Value::map([
                    ("value", Value::from(value.as_str())),
                    ("label", label.clone()),
                ])
            })
            .collect();
        Value::map([
            ("needed", Value::Bool(self.needed)),
            ("heading", Value::from(self.heading.as_str())),
            ("headingLevel", Value::Int(i64::from(self.heading_level))),
            ("description", Value::from(self.description.as_str())),
            (
                "error",
                self.error.as_deref().map_or(Value::Null, Value::from),
            ),
            ("types", Value::List(types)),
            ("connectionType", Value::from(self.connection_type.as_str())),
            ("hostname", Value::from(self.hostname.as_str())),
            ("username", Value::from(self.username.as_str())),
            ("publicKey", Value::from(self.public_key.as_str())),
            ("privateKey", Value::from("")),
            (
                "labels",
                Value::map([
                    ("username", Value::from(self.labels.username.as_str())),
                    ("password", Value::from(self.labels.password.as_str())),
                ]),
            ),
            ("hostnameLocked", Value::Bool(self.hostname_locked)),
            ("usernameLocked", Value::Bool(self.username_locked)),
            ("passwordLocked", Value::Bool(self.password_locked)),
            (
                "connectionTypeLocked",
                Value::Bool(self.connection_type_locked),
            ),
            ("publicKeyLocked", Value::Bool(self.public_key_locked)),
            ("privateKeyLocked", Value::Bool(self.private_key_locked)),
        ])
    }
}

/// The values a form shows, and the credentials its `fs_ftp_connection_types` filter is given.
pub(crate) struct FormValues {
    /// The host, with `:port` when the port is not `empty()`.
    pub hostname: String,
    pub username: String,
    pub public_key: String,
    pub connection_type: String,
    /// The merged credentials array (secrets included, as the reference gives them to the filter).
    pub credentials: Value,
}

impl FormValues {
    /// From merged credentials, as the route merges them.
    pub(crate) fn of_merged(merged: &Merged) -> FormValues {
        FormValues {
            hostname: merged.host_and_port(),
            username: merged.text("username"),
            public_key: merged.text("public_key"),
            connection_type: merged.text("connection_type"),
            credentials: merged.to_value(),
        }
    }

    /// From the contract's credentials.
    fn of_credentials(c: &FsCredentials) -> FormValues {
        let port = c.port.filter(|p| *p != 0);
        let mut hostname = c.hostname.clone();
        if let Some(port) = port {
            hostname.push_str(&format!(":{port}"));
        }
        let kind = connection_type_name(c.connection_type);
        let mut credentials = vec![
            ("hostname", Value::from(c.hostname.as_str())),
            ("username", Value::from(c.username.as_str())),
            ("password", Value::from(c.password.as_str())),
            ("public_key", Value::from(c.public_key.as_str())),
            ("private_key", Value::from(c.private_key.as_str())),
        ];
        if let Some(port) = port {
            credentials.push(("port", Value::from(port.to_string())));
        }
        credentials.push(("connection_type", Value::from(kind)));
        FormValues {
            hostname,
            username: c.username.clone(),
            public_key: c.public_key.as_str().to_owned(),
            connection_type: kind.to_owned(),
            credentials: Value::map(credentials),
        }
    }
}

/// The form's `connection_type` value.
fn connection_type_name(kind: ConnectionType) -> &'static str {
    match kind {
        ConnectionType::Ftp => "ftp",
        ConnectionType::Ftps => "ftps",
        ConnectionType::Ssh => "ssh",
    }
}

/// `_wp_admin_filesystem_credentials_route_form()` over the contract's credentials: the form for `credentials` on
/// `method`, `needed` when there is an `error` or they are incomplete. Fires `fs_ftp_connection_types`.
/// `heading_level` is the page's: 1 on the Plugins pages, else 2 (the reference's `$pagenow` test).
pub fn form(
    p: &ExtensionPorts,
    credentials: &FsCredentials,
    method: &FsMethod,
    error: FormError,
    context: &FsContext,
    heading_level: u8,
) -> Result<CredentialsForm, AdminError> {
    let fs = require(&p.filesystem, "filesystem")?;
    let complete = (!php_empty(&credentials.hostname)
        && !php_empty(&credentials.username)
        && !php_empty(credentials.password.as_str()))
        || (credentials.connection_type == ConnectionType::Ssh
            && !php_empty(credentials.public_key.as_str())
            && !php_empty(credentials.private_key.as_str()));
    let needed = error != FormError::None || !complete;
    let mut form = form_data(
        p,
        &FormValues::of_credentials(credentials),
        method_name(method),
        &error,
        &context_path(context),
        Some(fs.transports()),
        &fs.constants(),
        heading_level,
    )?;
    form.needed = needed;
    Ok(form)
}

/// `_wp_admin_filesystem_credentials_route_form( $submitted, '', $error, $context, $relaxed )` with `needed` set, as
/// the REST skin records it and a write asks again (`_wp_admin_filesystem_credentials_retry_form()`): the values
/// merged from what was submitted, the method asked for `context`, and the error without the request's secrets (an
/// error is redacted before it is escaped; its escaped form loses them too).
pub(crate) fn route_form(
    p: &ExtensionPorts,
    submitted: &Submitted,
    error: &FormError,
    context: &str,
    relaxed: bool,
    heading_level: u8,
) -> Result<CredentialsForm, ExtError> {
    let fs = require(&p.filesystem, "filesystem")?;
    let method = fs.method(&FsContext::Path(context.to_owned()), relaxed);
    let kind = method_name(&method);
    let constants = fs.constants();
    let merged = merge(p, submitted, kind, &constants)?;
    let mut form = form_data(
        p,
        &FormValues::of_merged(&merged),
        kind,
        error,
        context,
        Some(fs.transports()),
        &constants,
        heading_level,
    )?;
    form.needed = true;
    form.error = form
        .error
        .map(|text| redact(p.helpers.as_ref(), &text, submitted, &constants));
    Ok(form)
}

/// `_wp_admin_filesystem_credentials_form_data()`, its error made inline markup: the connection types the
/// `transports` offer, filtered by `fs_ftp_connection_types` (`None`: the filesystem area is unbound, no types are
/// offered and the filter does not fire), the texts, the values and the locks of `constants`. `needed` is `true`;
/// the caller decides it.
#[allow(clippy::too_many_arguments)]
pub(crate) fn form_data(
    p: &ExtensionPorts,
    values: &FormValues,
    kind: &str,
    error: &FormError,
    context: &str,
    transports: Option<Transports>,
    constants: &FsConstants,
    heading_level: u8,
) -> Result<CredentialsForm, AdminError> {
    let t = |text: &str| p.helpers.translate(text, None);
    let types = match transports {
        None => Vec::new(),
        Some(transports) => {
            let mut offered = Vec::new();
            if transports.ftp_ext || transports.sockets {
                offered.push(("ftp", Value::from(t("FTP"))));
            }
            // Only the FTP extension supports FTPS.
            if transports.ftp_ext {
                offered.push(("ftps", Value::from(t("FTPS (SSL)"))));
            }
            if transports.ssh2 {
                offered.push(("ssh", Value::from(t("SSH2"))));
            }
            let filtered = p
                .hooks
                .apply_filters(
                    "fs_ftp_connection_types",
                    &[
                        Value::map(offered),
                        values.credentials.clone(),
                        Value::from(kind),
                        Value::Bool(*error != FormError::None),
                        Value::from(context),
                    ],
                )
                .map_err(|failure| admin_error(failed(p, failure)))?;
            array_entries(filtered)
        }
    };
    let offers = |key: &str| {
        types
            .iter()
            .any(|(value, label)| value == key && *label != Value::Null)
    };

    let mut username_label = t("Username");
    let mut password_label = t("Password");
    let mut description =
        t("To perform the requested action, WordPress needs to access your web server.");
    description.push(' ');
    if offers("ftp") || offers("ftps") {
        if offers("ssh") {
            description.push_str(&t("Please enter your FTP or SSH credentials to proceed."));
            username_label = t("FTP/SSH Username");
            password_label = t("FTP/SSH Password");
        } else {
            description.push_str(&t("Please enter your FTP credentials to proceed."));
            username_label = t("FTP Username");
            password_label = t("FTP Password");
        }
        description.push(' ');
    }
    description.push_str(&t(
        "If you do not remember your credentials, you should contact your web host.",
    ));

    let error = match error {
        FormError::None => None,
        FormError::Generic => Some(t(
            "<strong>Error:</strong> Could not connect to the server. Please verify the settings are correct.",
        )),
        FormError::Fs(error) => Some(p.helpers.esc_html(&error.message)),
    }
    .map(|text| p.helpers.kses(&text, &KsesList::Tags(INLINE_MARKUP)));

    Ok(CredentialsForm {
        needed: true,
        heading: t("Connection Information"),
        heading_level,
        description,
        error,
        types,
        connection_type: values.connection_type.clone(),
        hostname: values.hostname.clone(),
        username: values.username.clone(),
        public_key: values.public_key.clone(),
        labels: FormLabels {
            username: username_label,
            password: password_label,
        },
        hostname_locked: constants.ftp_host.is_some(),
        username_locked: constants.ftp_user.is_some(),
        password_locked: constants.ftp_pass.is_some(),
        connection_type_locked: constants.ftp_ssl || constants.ftp_ssh,
        public_key_locked: constants.ftp_pubkey.is_some(),
        private_key_locked: constants.ftp_prikey.is_some(),
    })
}

/// `(array) $types` as `(value, label)` pairs: a map's entries, a list's with their indexes, a scalar as index 0,
/// nothing for `null`.
fn array_entries(value: Value) -> Vec<(String, Value)> {
    match value {
        Value::Map(fields) => fields.into_iter().collect(),
        Value::List(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        Value::Null => Vec::new(),
        other => vec![("0".to_owned(), other)],
    }
}

/// `_wp_admin_credentials_required( $form )`: `fs_credentials_required` (400), "Unable to connect to the filesystem.
/// Please confirm your credentials.", its data `{status, form}`.
pub fn credentials_required(p: &ExtensionPorts, form: CredentialsForm) -> ExtError {
    ExtError::new(
        "fs_credentials_required",
        p.helpers.translate(
            "Unable to connect to the filesystem. Please confirm your credentials.",
            None,
        ),
        400,
    )
    .with("form", form.to_value())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cast_of_the_filtered_types() {
        assert_eq!(array_entries(Value::Null), Vec::new());
        assert_eq!(
            array_entries(Value::List(vec![Value::from("FTP")])),
            vec![("0".to_owned(), Value::from("FTP"))]
        );
        assert_eq!(
            array_entries(Value::from("x")),
            vec![("0".to_owned(), Value::from("x"))]
        );
    }
}

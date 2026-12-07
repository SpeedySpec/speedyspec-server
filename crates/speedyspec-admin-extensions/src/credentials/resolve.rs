//! `wp_admin_filesystem_credentials()` (`AD/filesystem-credentials.php:68`) and its steps: the
//! `request_filesystem_credentials` filter and the filesystem method (`_wp_admin_filesystem_credentials_answer()`,
//! :207), the merge of the `FTP_*` constants, the submitted fields and the stored `ftp_credentials`
//! (`_wp_admin_filesystem_credentials_values()`, :258), whether they are complete (:330) and their storage (:346).

use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_filesystem_contracts::{
    ConnectionType, FsConstants, FsContext, FsCredentials, FsError, FsMethod, Resolved, Secret,
};
use speedyspec_wp_hooks_contracts::{HookValue, Key};

use super::{Submitted, php_empty};
use crate::value::{int_of, scalar_string};
use crate::{ExtError, ExtensionPorts, failed, require};

/// The option the credentials are kept in, without their secrets.
const OPTION: &str = "ftp_credentials";

/// What [`resolve`] decided.
#[derive(Debug, Clone)]
pub enum Answer {
    /// No credentials are needed ([`Resolved::Direct`]), or these connect.
    Resolved(Resolved),
    /// Credentials are needed and are missing (or the request failed to connect): the merged values, for the form.
    Incomplete(FsCredentials),
}

/// `wp_admin_filesystem_credentials( $submitted, $form_post, '', $error, $context, null, $relaxed )`: the
/// `request_filesystem_credentials` filter answers first (`true` or any other value than `false` or an array: none
/// needed; `false`: incomplete; an array: those credentials); then the filesystem method, where `direct` needs none;
/// then the `FTP_*` constants win over the submitted fields, which win over the stored `ftp_credentials`. Complete
/// credentials (and no `error`) are stored without the password, the port and the keys (the port joined to the
/// host; not autoloaded) and resolved; otherwise they are [`Answer::Incomplete`].
///
/// The filter fires even when the `filesystem` area is unbound; past it, an unbound area is
/// `AdminError::Unavailable { area: "filesystem" }`. A `WP_Error` cannot cross the hooks port, so the filter is given
/// `true` for an `error` (the reference's `bool|WP_Error`); the contract's named folders (`FsContext::Plugins`,
/// `FsContext::Themes`) have no path here and reach it as an empty string.
pub fn resolve(
    p: &ExtensionPorts,
    submitted: &Submitted,
    form_post: &str,
    error: Option<&FsError>,
    context: &FsContext,
    relaxed: bool,
) -> Result<Answer, AdminError> {
    let answer = filter_answer(
        p,
        form_post,
        Value::Bool(error.is_some()),
        &context_path(context),
        relaxed,
    )?;
    if let Some(answer) = answer {
        return match answer {
            // The form is built from the merged values, as the REST skin's route form is.
            Value::Bool(false) => {
                let fs = require(&p.filesystem, "filesystem")?;
                let method = fs.method(context, relaxed);
                let merged = merge(p, submitted, method_name(&method), &fs.constants())?;
                Ok(Answer::Incomplete(merged.credentials()))
            }
            Value::Map(_) | Value::List(_) => Ok(Answer::Resolved(Resolved::Credentials(
                Merged::from_value(&answer).credentials(),
            ))),
            _ => Ok(Answer::Resolved(Resolved::Direct)),
        };
    }
    let fs = require(&p.filesystem, "filesystem")?;
    let method = fs.method(context, relaxed);
    let kind = method_name(&method);
    if kind == "direct" {
        return Ok(Answer::Resolved(Resolved::Direct));
    }
    let merged = merge(p, submitted, kind, &fs.constants())?;
    if error.is_none() && merged.complete() {
        merged.store(p)?;
        return Ok(Answer::Resolved(Resolved::Credentials(
            merged.credentials(),
        )));
    }
    Ok(Answer::Incomplete(merged.credentials()))
}

/// `apply_filters( 'request_filesystem_credentials', '', $form_post, '', $error, $context, null, $relaxed )`: the
/// filter's answer, or `None` for the empty string that lets the caller go on.
pub(crate) fn filter_answer(
    p: &ExtensionPorts,
    form_post: &str,
    error: Value,
    context: &str,
    relaxed: bool,
) -> Result<Option<Value>, AdminError> {
    let answer = p
        .hooks
        .apply_filters(
            "request_filesystem_credentials",
            &[
                Value::from(""),
                Value::from(form_post),
                Value::from(""),
                error,
                Value::from(context),
                Value::Null,
                Value::Bool(relaxed),
            ],
        )
        .map_err(|failure| admin_error(failed(p, failure)))?;
    Ok((answer != Value::from("")).then_some(answer))
}

/// `get_filesystem_method()`'s answer as the string it is in PHP.
pub(crate) fn method_name(method: &FsMethod) -> &str {
    match method {
        FsMethod::Direct => "direct",
        FsMethod::Ssh2 => "ssh2",
        FsMethod::FtpExt => "ftpext",
        FsMethod::FtpSockets => "ftpsockets",
        FsMethod::Other(name) => name,
    }
}

/// The folder a hook is given for `context`: its path, or an empty string for a named folder.
pub(crate) fn context_path(context: &FsContext) -> String {
    match context {
        FsContext::Path(path) => path.clone(),
        FsContext::Plugins | FsContext::Themes => String::new(),
    }
}

/// An error as an admin failure (its data is dropped: a hook failure carries none).
pub(crate) fn admin_error(error: ExtError) -> AdminError {
    AdminError::Handler {
        code: error.code,
        message: error.message,
        status: error.status.unwrap_or(500),
    }
}

/// A failed option read or write, as the shell answers it.
fn internal(p: &ExtensionPorts) -> AdminError {
    AdminError::Handler {
        code: "ss_admin_error".into(),
        message: p
            .helpers
            .translate("The request could not be processed.", None),
        status: 500,
    }
}

/// `_wp_admin_filesystem_credentials_values( $submitted, $type )`: the stored `ftp_credentials`, then for each of the
/// host, user, password and keys its `FTP_*` constant, else the submitted value when not `empty()`, else what was
/// stored (or `''`); the scheme stripped from the host and a numeric port split off; the connection type decided
/// (`ssh` with `FTP_SSH` or `FS_METHOD` `ssh2`, `ftps` with `FTP_SSL` on `ftpext`, else the submitted one, else the
/// stored one, else `ftp`).
pub(crate) fn merge(
    p: &ExtensionPorts,
    submitted: &Submitted,
    kind: &str,
    constants: &FsConstants,
) -> Result<Merged, AdminError> {
    let stored = p
        .options
        .get_option(
            OPTION,
            Some(HookValue::Array(vec![
                (Key::Str("hostname".into()), HookValue::Str(String::new())),
                (Key::Str("username".into()), HookValue::Str(String::new())),
            ])),
        )
        .map_err(|_| internal(p))?;
    let mut merged = Merged::cast(&stored);

    let constant = |key: &str| -> Option<String> {
        match key {
            "hostname" => constants.ftp_host.clone(),
            "username" => constants.ftp_user.clone(),
            "password" => constants.ftp_pass.as_ref().map(|s| s.as_str().to_owned()),
            "public_key" => constants.ftp_pubkey.as_ref().map(|s| s.as_str().to_owned()),
            _ => constants.ftp_prikey.as_ref().map(|s| s.as_str().to_owned()),
        }
    };
    for key in [
        "hostname",
        "username",
        "password",
        "public_key",
        "private_key",
    ] {
        if let Some(value) = constant(key) {
            merged.set(key, HookValue::Str(value));
        } else if let Some(value) = submitted.get(key).filter(|v| !php_empty(v)) {
            merged.set(key, HookValue::Str(value.to_owned()));
        } else if !merged.isset(key) {
            merged.set(key, HookValue::Str(String::new()));
        }
    }

    let hostname = strip_schemes(&merged.text("hostname"));
    match hostname.find(':').filter(|at| *at > 0) {
        Some(at) => {
            let port = hostname[at + 1..].to_owned();
            merged.set("hostname", HookValue::Str(hostname[..at].to_owned()));
            merged.set("port", HookValue::Str(port.clone()));
            if !is_numeric(&port) {
                merged.unset("port");
            }
        }
        None => {
            merged.set("hostname", HookValue::Str(hostname));
            merged.unset("port");
        }
    }

    let submitted_type = submitted.get("connection_type").filter(|t| !php_empty(t));
    if constants.ftp_ssh || constants.fs_method.as_deref() == Some("ssh2") {
        merged.set("connection_type", HookValue::Str("ssh".into()));
    } else if constants.ftp_ssl && kind == "ftpext" {
        merged.set("connection_type", HookValue::Str("ftps".into()));
    } else if let Some(chosen) = submitted_type {
        merged.set("connection_type", HookValue::Str(chosen.to_owned()));
    } else if !merged.isset("connection_type") {
        merged.set("connection_type", HookValue::Str("ftp".into()));
    }
    Ok(merged)
}

/// Merged credentials, as the PHP array `_wp_admin_filesystem_credentials_values()` gives (what was stored keeps its
/// other keys and its order, so storing it back changes only what the merge changed). It holds the secrets and has no
/// `Debug`.
pub(crate) struct Merged {
    entries: Vec<(Key, HookValue)>,
}

impl Merged {
    /// `(array) $value`.
    fn cast(value: &HookValue) -> Merged {
        let entries = match &*value.read() {
            HookValue::Array(entries) => entries.clone(),
            HookValue::Null => Vec::new(),
            other => vec![(Key::Int(0), other.clone())],
        };
        Merged { entries }
    }

    /// The credentials a filter answered (an array, made an operation value).
    fn from_value(value: &Value) -> Merged {
        let entries = match value {
            Value::Map(fields) => fields
                .iter()
                .map(|(k, v)| (Key::Str(k.clone()), hook_of(v)))
                .collect(),
            Value::List(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), hook_of(v)))
                .collect(),
            _ => Vec::new(),
        };
        Merged { entries }
    }

    fn get(&self, key: &str) -> Option<&HookValue> {
        self.entries
            .iter()
            .find(|(k, _)| matches!(k, Key::Str(name) if name == key))
            .map(|(_, v)| v)
    }

    fn set(&mut self, key: &str, value: HookValue) {
        match self
            .entries
            .iter_mut()
            .find(|(k, _)| matches!(k, Key::Str(name) if name == key))
        {
            Some((_, slot)) => *slot = value,
            None => self.entries.push((Key::Str(key.to_owned()), value)),
        }
    }

    fn unset(&mut self, key: &str) {
        self.entries
            .retain(|(k, _)| !matches!(k, Key::Str(name) if name == key));
    }

    /// `isset( $credentials[ $key ] )`.
    fn isset(&self, key: &str) -> bool {
        self.get(key)
            .is_some_and(|v| !matches!(&*v.read(), HookValue::Null))
    }

    /// `(string) $credentials[ $key ]` for a scalar; `''` when it is missing or not a scalar.
    pub(crate) fn text(&self, key: &str) -> String {
        self.get(key)
            .and_then(|v| scalar_string(&value_of(&v.read())))
            .unwrap_or_default()
    }

    /// `! empty( $credentials[ $key ] )`.
    fn filled(&self, key: &str) -> bool {
        self.get(key).is_some_and(|v| !hook_empty(&v.read()))
    }

    /// `_wp_admin_filesystem_credentials_complete( $credentials, false )`: a host, a user and a password, or SSH with
    /// both keys.
    pub(crate) fn complete(&self) -> bool {
        (self.filled("hostname") && self.filled("username") && self.filled("password"))
            || (self.text("connection_type") == "ssh"
                && self.filled("public_key")
                && self.filled("private_key"))
    }

    /// The host as the form shows it: with `:port` when the port is not `empty()`.
    pub(crate) fn host_and_port(&self) -> String {
        let mut hostname = self.text("hostname");
        if self.filled("port") {
            hostname.push(':');
            hostname.push_str(&self.text("port"));
        }
        hostname
    }

    /// `_wp_admin_filesystem_credentials_store()`: `update_option( 'ftp_credentials', … , false )` with the port
    /// joined to the host and without the password, the port and the keys.
    fn store(&self, p: &ExtensionPorts) -> Result<(), AdminError> {
        let mut stored = Merged {
            entries: self.entries.clone(),
        };
        if self.filled("port") {
            stored.set("hostname", HookValue::Str(self.host_and_port()));
        }
        for key in ["password", "port", "private_key", "public_key"] {
            stored.unset(key);
        }
        p.options
            .update_option(
                OPTION,
                HookValue::Array(stored.entries),
                HookValue::Bool(false),
            )
            .map(drop)
            .map_err(|_| internal(p))
    }

    /// The array as an operation value, for a filter (`fs_ftp_connection_types`' `$credentials`).
    pub(crate) fn to_value(&self) -> Value {
        value_of(&HookValue::Array(self.entries.clone()))
    }

    /// The credentials the contract connects with. A numeric port that is no TCP port stays on the host, where
    /// connecting fails as the reference's would; a port of `0` is none (the transports' default).
    pub(crate) fn credentials(&self) -> FsCredentials {
        let mut hostname = self.text("hostname");
        let mut port = None;
        let text = self.text("port");
        if self.filled("port") {
            match u16::try_from(int_of(&text)) {
                Ok(0) => {}
                Ok(number) => port = Some(number),
                Err(_) => {
                    hostname.push(':');
                    hostname.push_str(&text);
                }
            }
        }
        FsCredentials {
            hostname,
            port,
            username: self.text("username"),
            password: Secret::new(self.text("password")),
            public_key: Secret::new(self.text("public_key")),
            private_key: Secret::new(self.text("private_key")),
            connection_type: connection_type(&self.text("connection_type")),
        }
    }
}

/// The contract's connection type for the form's value: `ftp` for any other value than `ftps` or `ssh`.
pub(crate) fn connection_type(value: &str) -> ConnectionType {
    match value {
        "ftps" => ConnectionType::Ftps,
        "ssh" => ConnectionType::Ssh,
        _ => ConnectionType::Ftp,
    }
}

/// `preg_replace( '|\w+://|', '', $hostname )`: every scheme taken out.
fn strip_schemes(hostname: &str) -> String {
    let bytes = hostname.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = String::with_capacity(hostname.len());
    let mut i = 0;
    while i < bytes.len() {
        if word(bytes[i]) {
            let end = i + bytes[i..].iter().take_while(|b| word(**b)).count();
            if hostname[end..].starts_with("://") {
                i = end + 3;
            } else {
                out.push_str(&hostname[i..end]);
                i = end;
            }
        } else {
            let len = hostname[i..].chars().next().map_or(1, char::len_utf8);
            out.push_str(&hostname[i..i + len]);
            i += len;
        }
    }
    out
}

/// PHP 8's `is_numeric()` for a string: optional white space around, an optional sign, digits with an optional
/// fraction (or a fraction alone), an optional exponent.
pub(crate) fn is_numeric(text: &str) -> bool {
    let space = [' ', '\t', '\n', '\r', '\x0b', '\x0c'];
    let s = text.trim_start_matches(space).trim_end_matches(space);
    let b = s.as_bytes();
    let mut i = usize::from(matches!(b.first(), Some(b'+' | b'-')));
    let digits = |from: usize| {
        b[from.min(b.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let whole = digits(i);
    i += whole;
    let mut fraction = 0;
    if b.get(i) == Some(&b'.') {
        fraction = digits(i + 1);
        i += 1 + fraction;
    }
    if whole + fraction == 0 {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(b.get(i + 1), Some(b'+' | b'-')));
        let exponent = digits(i + 1 + sign);
        if exponent == 0 {
            return false;
        }
        i += 1 + sign + exponent;
    }
    i == b.len()
}

/// PHP's `empty()` for a hook value.
fn hook_empty(value: &HookValue) -> bool {
    match value {
        HookValue::Null | HookValue::Bool(false) | HookValue::Int(0) => true,
        HookValue::Float(f) => *f == 0.0,
        HookValue::Str(s) => php_empty(s),
        HookValue::Bytes(b) => b.is_empty() || b == b"0",
        HookValue::Array(entries) => entries.is_empty(),
        _ => false,
    }
}

/// A hook value as an operation value: an array whose keys are `0..n` in order is a list, any other a map.
pub(crate) fn value_of(value: &HookValue) -> Value {
    match value {
        HookValue::Null | HookValue::Opaque(_) => Value::Null,
        HookValue::Bool(b) => Value::Bool(*b),
        HookValue::Int(i) => Value::Int(*i),
        HookValue::Float(f) => Value::Float(*f),
        HookValue::Str(s) => Value::String(s.clone()),
        HookValue::Bytes(b) => Value::Binary(b.clone()),
        HookValue::Array(entries) => {
            let list = entries
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == Key::Int(i as i64));
            if list {
                Value::List(entries.iter().map(|(_, v)| value_of(&v.read())).collect())
            } else {
                Value::Map(
                    entries
                        .iter()
                        .map(|(k, v)| {
                            let key = match k {
                                Key::Int(i) => i.to_string(),
                                Key::Str(s) => s.clone(),
                            };
                            (key, value_of(&v.read()))
                        })
                        .collect(),
                )
            }
        }
    }
}

/// An operation value as a hook value.
pub(crate) fn hook_of(value: &Value) -> HookValue {
    match value {
        Value::Null => HookValue::Null,
        Value::Bool(b) => HookValue::Bool(*b),
        Value::Int(i) => HookValue::Int(*i),
        Value::Float(f) => HookValue::Float(*f),
        Value::String(s) => HookValue::Str(s.clone()),
        Value::Binary(b) => HookValue::Bytes(b.clone()),
        Value::DateTime(t) => HookValue::Str(t.to_string()),
        Value::List(items) => HookValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), hook_of(v)))
                .collect(),
        ),
        Value::Map(fields) => HookValue::Array(
            fields
                .iter()
                .map(|(k, v)| (Key::Str(k.clone()), hook_of(v)))
                .collect(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes_are_stripped_everywhere() {
        assert_eq!(strip_schemes("ftp://h.example:21"), "h.example:21");
        assert_eq!(strip_schemes("sftp://a_b://h"), "h");
        assert_eq!(strip_schemes("h.example"), "h.example");
        assert_eq!(strip_schemes("://h"), "://h");
        assert_eq!(strip_schemes("é://h"), "é://h");
    }

    #[test]
    fn is_numeric_is_phps() {
        for yes in [
            "21", " 21", "21 ", "+21", "-1", "2.5", ".5", "5.", "1e3", "1E-2",
        ] {
            assert!(is_numeric(yes), "{yes:?}");
        }
        for no in ["", " ", "x", "21x", "0x1A", "1e", ".", "+", "1 2"] {
            assert!(!is_numeric(no), "{no:?}");
        }
    }
}

//! The notices a write gives (`_wp_admin_privacy_notice()`): the arguments of `add_settings_error()`, which the
//! classic screen prints after the write and a route answers as `{ type, code, markup }`.

/// One notice: `{ setting, code, message, type }`; the setting is also its code, as on the classic screens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivacyNotice {
    pub setting: String,
    pub code: String,
    /// The message, markup kept.
    pub message: String,
    /// `error` or `success`.
    pub kind: String,
}

impl PrivacyNotice {
    /// `_wp_admin_privacy_notice( $setting, $message, 'error' )`.
    pub fn error(setting: &str, message: String) -> Self {
        Self::new(setting, message, "error")
    }

    /// `_wp_admin_privacy_notice( $setting, $message, 'success' )`.
    pub fn success(setting: &str, message: String) -> Self {
        Self::new(setting, message, "success")
    }

    fn new(setting: &str, message: String, kind: &str) -> Self {
        PrivacyNotice {
            setting: setting.to_owned(),
            code: setting.to_owned(),
            message,
            kind: kind.to_owned(),
        }
    }
}

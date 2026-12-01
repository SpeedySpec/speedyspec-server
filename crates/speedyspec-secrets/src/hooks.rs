//! The Observer side of the Secrets API: the action fired after a secret changes.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) fires an action when a secret changes. SpeedySpec
//! names it `speedyspec_secret_changed`, and its arguments carry fingerprints, never a value.

use speedyspec_secrets_contracts::{Scope, SecretName, SecretsError};
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookName, HookValue};

/// The action fired after each set and each delete that removed a secret.
pub const SECRET_CHANGED: &str = "speedyspec_secret_changed";

/// What changed, as the action's arguments: `name, scope_label, old_fingerprint, new_fingerprint, actor,
/// timestamp`. A missing fingerprint (no secret before, or none after) is the empty string.
pub(crate) struct Change<'a> {
    pub(crate) name: &'a SecretName,
    pub(crate) scope: &'a Scope,
    pub(crate) old_fingerprint: Option<&'a str>,
    pub(crate) new_fingerprint: Option<&'a str>,
    pub(crate) actor: i64,
    pub(crate) timestamp: i64,
}

/// `do_action( 'speedyspec_secret_changed', ... )`, through the fast path when nothing listens. A callback's
/// failure is [`SecretsError::Hook`].
pub(crate) fn secret_changed(hooks: &dyn HookApi, change: &Change<'_>) -> Result<(), SecretsError> {
    let hook = HookName::from(SECRET_CHANGED);
    if hooks.skip_if_empty(&hook, Count::Actions)? {
        return Ok(());
    }
    let fp = |f: Option<&str>| HookValue::Str(f.unwrap_or_default().to_owned());
    hooks.do_action(
        &hook,
        vec![
            HookValue::Str(change.name.as_str().to_owned()),
            HookValue::Str(change.scope.aad_label()),
            fp(change.old_fingerprint),
            fp(change.new_fingerprint),
            HookValue::Int(change.actor),
            HookValue::Int(change.timestamp),
        ],
    )?;
    Ok(())
}

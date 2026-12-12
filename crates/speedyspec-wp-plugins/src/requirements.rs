//! `validate_plugin_requirements()` (wp-admin/includes/plugin.php, WordPress 7.2-RC2): the plugin's
//! `Requires at least`, `Requires PHP` and `Requires Plugins` headers against this site, with RC2's error codes and
//! HTML messages, then the `validate_plugin_requirements` filter.

use speedyspec_php_serialize::semantics::{bytes_truthy, is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_plugins_contracts::{Dependency, PluginError, PluginFile};

use crate::catalog::try_sprintf;
use crate::headers::string_key;
use crate::state::{State, StateError};
use crate::version::{is_php_version_compatible, is_wp_version_compatible};

/// What `validate_plugin_requirements()` returned.
#[derive(Debug, Clone)]
pub enum Requirements {
    /// A core check failed: RC2's `WP_Error` (`plugin_wp_php_incompatible`, `plugin_php_incompatible`,
    /// `plugin_wp_incompatible` or `plugin_missing_dependencies`). The filter did not run.
    Unmet(PluginError),
    /// The core checks passed, and this is what the `validate_plugin_requirements` filter answered for `true`: `true`
    /// unless a callback changed it, possibly to a `WP_Error` object, kept as the filter returned it.
    Filtered(HookValue),
}

/// `sprintf()`, failing as PHP's `ArgumentCountError` does.
fn format(format: &str, args: &[&str]) -> Result<String, StateError> {
    try_sprintf(format, args).map_err(StateError::ArgumentCount)
}

/// A header value as text (lossily, when it is not UTF-8), `''` when it is empty or absent, as
/// `! empty( $plugin_headers[ $name ] ) ? $plugin_headers[ $name ] : ''` reads it.
fn requirement(value: Option<&PhpValue>) -> String {
    match value {
        Some(v) if !is_empty(v) => String::from_utf8_lossy(&to_php_string(v)).into_owned(),
        _ => String::new(),
    }
}

impl State {
    /// `_x( $text, 'plugin' )`.
    fn translate_plugin_context(&self, text: &str) -> String {
        self.deps
            .env
            .translate_with_context(text, "plugin", "default")
    }

    /// `validate_plugin_requirements( $plugin )`: `get_plugin_data( WP_PLUGIN_DIR . '/' . $plugin )` (markup and
    /// translation on), the WordPress and PHP versions it requires, then its unmet dependencies; when every check
    /// passes, the `validate_plugin_requirements` filter's answer for `true`.
    ///
    /// Hooks inside, in RC2's order: `get_plugin_data()`'s; `gettext` for the "Learn more about updating PHP" link,
    /// then `wp_update_php_url` and `wp_update_php_annotation` (asked for lazily, before the checks, as RC2 computes
    /// them); on a version failure the `_x()` message; for unmet dependencies `WP_Plugin_Dependencies`' own, `_n()`,
    /// `wp_get_list_item_separator()`, then the link text and `admin_url`/`network_admin_url` (or the "contact your
    /// network administrator" text); when every check passes, `validate_plugin_requirements` with
    /// `( true, $plugin )`.
    pub fn validate_requirements(&self, plugin: &str) -> Result<Requirements, StateError> {
        let headers = self
            .deps
            .catalog
            .data(&self.plugin_path(plugin.as_bytes()), true, true)?;
        let requires = requirement(headers.get("RequiresWP"));
        let requires_php = requirement(headers.get("RequiresPHP"));
        let name = headers.text("Name");

        let env = &self.deps.env;
        // The check reads wp_get_wp_version(); the messages print get_bloginfo( 'version' ) ($wp_version).
        let wp_version = env.wp_version();
        let php_version = env.php_version();
        let compatible_wp = is_wp_version_compatible(&requires, &wp_version);
        let compatible_php = is_php_version_compatible(&requires_php, &php_version);

        let learn_more = self.translate("<a href=\"%s\">Learn more about updating PHP</a>.");
        let mut php_update_message =
            format!("</p><p>{}", format(&learn_more, &[&env.update_php_url()])?);
        if let Some(annotation) = env
            .update_php_annotation()
            .filter(|a| bytes_truthy(a.as_bytes()))
        {
            php_update_message.push_str(&format!("</p><p><em>{annotation}</em>"));
        }

        let unmet = |code: &str, message: String| {
            Ok(Requirements::Unmet(PluginError {
                code: code.to_owned(),
                message,
                data: PhpValue::Null,
            }))
        };
        if !compatible_wp && !compatible_php {
            let text = self.translate_plugin_context(
                "<strong>Error:</strong> Current versions of WordPress (%1$s) and PHP (%2$s) do not meet minimum \
                 requirements for %3$s. The plugin requires WordPress %4$s and PHP %5$s.",
            );
            let body = format(
                &text,
                &[
                    &env.bloginfo_version(),
                    &php_version,
                    &name,
                    &requires,
                    &requires_php,
                ],
            )?;
            return unmet(
                "plugin_wp_php_incompatible",
                format!("<p>{body}{php_update_message}</p>"),
            );
        } else if !compatible_php {
            let text = self.translate_plugin_context(
                "<strong>Error:</strong> Current PHP version (%1$s) does not meet minimum requirements for %2$s. The \
                 plugin requires PHP %3$s.",
            );
            let body = format(&text, &[&php_version, &name, &requires_php])?;
            return unmet(
                "plugin_php_incompatible",
                format!("<p>{body}{php_update_message}</p>"),
            );
        } else if !compatible_wp {
            let text = self.translate_plugin_context(
                "<strong>Error:</strong> Current WordPress version (%1$s) does not meet minimum requirements for %2$s. \
                 The plugin requires WordPress %3$s.",
            );
            let body = format(&text, &[&env.bloginfo_version(), &name, &requires])?;
            return unmet("plugin_wp_incompatible", format!("<p>{body}</p>"));
        }

        let file = PluginFile::from_validated(plugin.to_owned());
        let dependencies = self
            .deps
            .dependencies
            .unmet(&file)
            .map_err(StateError::Port)?;
        if !dependencies.is_empty() {
            return Ok(Requirements::Unmet(
                self.missing_dependencies(&name, dependencies)?,
            ));
        }

        let answer = self.deps.hooks.apply_filters(
            &HookName::from("validate_plugin_requirements"),
            HookValue::Bool(true),
            vec![HookValue::Str(plugin.to_owned())],
        )?;
        Ok(Requirements::Filtered(answer))
    }

    /// The `plugin_missing_dependencies` error: the names of the unmet dependencies in the message, and as data
    /// `array( 'not_installed' => array( slug => name ), 'inactive' => array( slug => name ) )`, each group present
    /// only when it has an entry, in the order its first entry came.
    fn missing_dependencies(
        &self,
        name: &str,
        dependencies: Vec<(String, String, Dependency)>,
    ) -> Result<PluginError, StateError> {
        let mut groups: Vec<(PhpKey, PhpValue)> = Vec::new();
        let mut names: Vec<String> = Vec::new();
        for (slug, dependency_name, why) in dependencies {
            let group = match why {
                Dependency::NotInstalled => "not_installed",
                Dependency::Inactive => "inactive",
            };
            let group_key = PhpKey::Str(group.as_bytes().to_vec());
            let at = match groups.iter().position(|(k, _)| *k == group_key) {
                Some(at) => at,
                None => {
                    groups.push((group_key, PhpValue::Array(Vec::new())));
                    groups.len() - 1
                }
            };
            if let PhpValue::Array(entries) = &mut groups[at].1 {
                let key = string_key(slug.into_bytes());
                let value = PhpValue::Str(dependency_name.as_bytes().to_vec());
                match entries.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = value,
                    None => entries.push((key, value)),
                }
            }
            names.push(dependency_name);
        }

        let env = &self.deps.env;
        let count = i64::try_from(names.len()).unwrap_or(i64::MAX);
        let text = env.translate_plural(
            "<strong>Error:</strong> %1$s requires %2$d plugin to be installed and activated: %3$s.",
            "<strong>Error:</strong> %1$s requires %2$d plugins to be installed and activated: %3$s.",
            count,
            "default",
        );
        let list = names.join(&env.list_item_separator());
        let mut error_message = format(&text, &[name, &count.to_string(), &list])?;

        if env.is_multisite() {
            if env.can_manage_network_plugins() {
                let link = self.translate("<a href=\"%s\">Manage plugins</a>.");
                error_message.push(' ');
                error_message.push_str(&format(&link, &[&env.network_plugins_admin_url()])?);
            } else {
                error_message.push(' ');
                error_message
                    .push_str(&self.translate("Please contact your network administrator."));
            }
        } else {
            let link = self.translate("<a href=\"%s\">Manage plugins</a>.");
            error_message.push(' ');
            error_message.push_str(&format(&link, &[&env.plugins_admin_url()])?);
        }

        Ok(PluginError {
            code: "plugin_missing_dependencies".to_owned(),
            message: format!("<p>{error_message}</p>"),
            data: PhpValue::Array(groups),
        })
    }
}

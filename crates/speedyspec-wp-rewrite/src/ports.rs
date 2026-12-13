use std::rc::Rc;

use speedyspec_routing::Rule;
use speedyspec_wp_hooks::WpHookApi;
use speedyspec_wp_hooks_contracts::{HookName, HookValue, Key};
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_rewrite_contracts::{RandomContentRedirects, RewriteError, RewriteOptions};

/// [`RandomContentRedirects`] over the Hook API: `(bool) apply_filters( 'wp_enable_random_content_redirect', true )`,
/// as query.php has it.
pub struct FilteredRandomContentRedirects {
    hooks: Rc<WpHookApi>,
}

impl FilteredRandomContentRedirects {
    pub fn new(hooks: Rc<WpHookApi>) -> FilteredRandomContentRedirects {
        FilteredRandomContentRedirects { hooks }
    }
}

impl RandomContentRedirects for FilteredRandomContentRedirects {
    fn enabled(&self) -> Result<bool, RewriteError> {
        let enabled = self.hooks.apply_filters(
            &HookName::from("wp_enable_random_content_redirect"),
            HookValue::Bool(true),
            vec![],
        )?;
        Ok(php_bool(&enabled.read()))
    }
}

/// PHP's `(bool)` cast.
fn php_bool(value: &HookValue) -> bool {
    match value {
        HookValue::Null | HookValue::Bool(false) => false,
        HookValue::Bool(true) | HookValue::Opaque(_) => true,
        HookValue::Int(i) => *i != 0,
        HookValue::Float(f) => *f != 0.0,
        HookValue::Str(s) => !s.is_empty() && s != "0",
        HookValue::Bytes(b) => !b.is_empty() && b.as_slice() != b"0",
        HookValue::Array(items) => !items.is_empty(),
    }
}

/// [`RewriteOptions`] over the options contracts (Adapter).
pub struct OptionsRewriteOptions {
    api: Rc<dyn Options>,
}

impl OptionsRewriteOptions {
    pub fn new(api: Rc<dyn Options>) -> OptionsRewriteOptions {
        OptionsRewriteOptions { api }
    }
}

fn options_error(err: impl std::fmt::Display) -> RewriteError {
    RewriteError::new(err.to_string())
}

/// Reads an option value as WordPress stores `rewrite_rules`: an array of regex => query.
pub fn rules_from_value(value: &HookValue) -> Option<Vec<Rule>> {
    let HookValue::Array(items) = value else {
        return None;
    };
    if items.is_empty() {
        return None;
    }
    let rules = items
        .iter()
        .map(|(key, query)| {
            let pattern = match key {
                Key::Str(s) => s.clone(),
                Key::Int(i) => i.to_string(),
            };
            let query = match query {
                HookValue::Str(s) => s.clone(),
                HookValue::Int(i) => i.to_string(),
                _ => String::new(),
            };
            Rule { pattern, query }
        })
        .collect();
    Some(rules)
}

/// Writes rules as the PHP array WordPress stores.
pub fn rules_to_value(rules: &[Rule]) -> HookValue {
    HookValue::Array(
        rules
            .iter()
            .map(|rule| {
                (
                    Key::Str(rule.pattern.clone()),
                    HookValue::Str(rule.query.clone()),
                )
            })
            .collect(),
    )
}

impl RewriteOptions for OptionsRewriteOptions {
    fn get(&self, name: &str) -> Result<Option<String>, RewriteError> {
        let value = self
            .api
            .get_option(name, None)
            .map_err(options_error)?
            .read()
            .into_owned();
        Ok(match value {
            HookValue::Str(s) => Some(s),
            HookValue::Int(i) => Some(i.to_string()),
            _ => None,
        })
    }

    fn get_string(&self, name: &str) -> Result<Option<String>, RewriteError> {
        let value = self
            .api
            .get_option(name, None)
            .map_err(options_error)?
            .read()
            .into_owned();
        Ok(match value {
            HookValue::Str(s) => Some(s),
            _ => None,
        })
    }

    fn rules(&self) -> Result<Option<Vec<Rule>>, RewriteError> {
        let value = self
            .api
            .get_option("rewrite_rules", None)
            .map_err(options_error)?
            .read()
            .into_owned();
        Ok(rules_from_value(&value))
    }

    fn set_rules(&self, rules: &[Rule]) -> Result<(), RewriteError> {
        self.api
            .update_option("rewrite_rules", rules_to_value(rules), HookValue::Null)
            .map_err(options_error)?;
        Ok(())
    }

    fn delete_rules(&self) -> Result<(), RewriteError> {
        self.api
            .delete_option("rewrite_rules")
            .map_err(options_error)?;
        Ok(())
    }

    fn update(&self, name: &str, value: &str) -> Result<(), RewriteError> {
        self.api
            .update_option(name, HookValue::Str(value.into()), HookValue::Null)
            .map_err(options_error)?;
        Ok(())
    }
}

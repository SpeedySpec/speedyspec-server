//! A plugin's header array, as `get_plugin_data()` returns it, and the `get_file_data()` read behind it.

use speedyspec_php_serialize::semantics::{
    array_merge, bytes_truthy, get, is_integer_key, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_file_header::scan_bytes;
use speedyspec_wp_plugins_contracts::PluginData;

use crate::CatalogError;

/// `get_plugin_data()`'s `$default_headers`: field, then the header name the file spells it with.
pub(crate) const DEFAULT_HEADERS: [(&str, &str); 14] = [
    ("Name", "Plugin Name"),
    ("PluginURI", "Plugin URI"),
    ("Version", "Version"),
    ("Description", "Description"),
    ("Author", "Author"),
    ("AuthorURI", "Author URI"),
    ("TextDomain", "Text Domain"),
    ("DomainPath", "Domain Path"),
    ("Network", "Network"),
    ("RequiresWP", "Requires at least"),
    ("RequiresPHP", "Requires PHP"),
    ("UpdateURI", "Update URI"),
    ("RequiresPlugins", "Requires Plugins"),
    // Site Wide Only is deprecated in favor of Network.
    ("_sitewide", "Site Wide Only"),
];

/// A plugin's header array exactly as PHP holds it: RC2's keys in RC2's order (`Name` … `RequiresPlugins`, then
/// `Title` and `AuthorName`), any `extra_plugin_headers` first, string values (bytes, so a value that is not UTF-8
/// stays as PHP has it) and `Network` as a bool.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PluginHeaders {
    /// The array's entries, in order.
    pub fields: Vec<(PhpKey, PhpValue)>,
}

impl PluginHeaders {
    /// `$plugin_data['name']`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&PhpValue> {
        get(&self.fields, name)
    }

    /// `(string) $plugin_data['name']`, lossily as UTF-8; `""` when absent.
    #[must_use]
    pub fn text(&self, name: &str) -> String {
        self.get(name)
            .map(|v| String::from_utf8_lossy(&to_php_string(v)).into_owned())
            .unwrap_or_default()
    }

    /// The array as a PHP value.
    #[must_use]
    pub fn to_value(&self) -> PhpValue {
        PhpValue::Array(self.fields.clone())
    }

    /// The typed view the admin reads, for the plugin at `file`.
    ///
    /// `requires_plugins` is the `Requires Plugins` header split on commas and trimmed, as written; slug
    /// sanitizing (`WP_Plugin_Dependencies::sanitize_dependency_slugs()`) belongs to the dependencies port.
    #[must_use]
    pub fn to_plugin_data(&self, file: &str) -> PluginData {
        let requires = self.text("RequiresPlugins");
        PluginData {
            file: file.to_owned(),
            name: self.text("Name"),
            plugin_uri: self.text("PluginURI"),
            version: self.text("Version"),
            description: self.text("Description"),
            author: self.text("Author"),
            author_uri: self.text("AuthorURI"),
            text_domain: self.text("TextDomain"),
            domain_path: self.text("DomainPath"),
            network: matches!(self.get("Network"), Some(v) if !speedyspec_php_serialize::semantics::is_empty(v)),
            requires_wp: self.text("RequiresWP"),
            requires_php: self.text("RequiresPHP"),
            update_uri: self.text("UpdateURI"),
            requires_plugins: if requires.is_empty() {
                Vec::new()
            } else {
                requires.split(',').map(|s| s.trim().to_owned()).collect()
            },
            title: self.text("Title"),
            author_name: self.text("AuthorName"),
        }
    }
}

/// PHP's name for a value's type, as a `TypeError` message spells it.
pub(crate) fn type_name(value: &PhpValue) -> &'static str {
    match value {
        PhpValue::Null => "null",
        PhpValue::Bool(true) => "true",
        PhpValue::Bool(false) => "false",
        PhpValue::Int(_) => "int",
        PhpValue::Float(_) => "float",
        PhpValue::Str(_) => "string",
        PhpValue::Array(_) => "array",
        _ => "object",
    }
}

/// `get_file_data( $file, $default_headers, 'plugin' )` over the file's first 8 KiB, with `extra` the value the
/// `extra_plugin_headers` filter answered.
///
/// `array_merge( array_combine( $extra, $extra ), $default_headers )`, then each header's value scanned from
/// `head`.
pub(crate) fn file_data(
    head: &[u8],
    extra: &PhpValue,
) -> Result<Vec<(PhpKey, PhpValue)>, CatalogError> {
    let defaults: Vec<(PhpKey, PhpValue)> = DEFAULT_HEADERS
        .iter()
        .map(|(field, name)| {
            (
                PhpKey::Str(field.as_bytes().to_vec()),
                PhpValue::Str(name.as_bytes().to_vec()),
            )
        })
        .collect();

    // $all_headers = $extra_headers ? array_merge( array_combine(...), (array) $default_headers ) : $default_headers.
    let mut all = if speedyspec_php_serialize::semantics::is_empty(extra) {
        defaults
    } else {
        let PhpValue::Array(extra) = extra else {
            return Err(CatalogError::Type(format!(
                "array_combine(): Argument #1 ($keys) must be of type array, {} given",
                type_name(extra)
            )));
        };
        let mut combined: Vec<(PhpKey, PhpValue)> = Vec::with_capacity(extra.len());
        for (_, value) in extra {
            // array_combine() keys an int as itself and anything else by its string form (zend_symtable_update),
            // so `false` and `null` key "", `true` keys 1 and a float keeps its decimal string.
            let key = match value {
                PhpValue::Int(i) => PhpKey::Int(*i),
                other => string_key(to_php_string(other)),
            };
            match combined.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value.clone(),
                None => combined.push((key, value.clone())),
            }
        }
        array_merge(combined, defaults)
    };

    // foreach ( $all_headers as $field => $regex ): preg_quote( $regex ) needs a string.
    let mut names = Vec::with_capacity(all.len());
    for (_, regex) in &all {
        if let PhpValue::Array(_) = regex {
            return Err(CatalogError::Type(
                "preg_quote(): Argument #1 ($str) must be of type string, array given".to_owned(),
            ));
        }
        names.push(to_php_string(regex));
    }
    let refs: Vec<&[u8]> = names.iter().map(Vec::as_slice).collect();
    for ((_, value), found) in all.iter_mut().zip(scan_bytes(head, &refs)) {
        *value = PhpValue::Str(found);
    }
    Ok(all)
}

/// A string used as an array key: integer-like strings become int keys, as PHP's symbol tables do.
pub(crate) fn string_key(bytes: Vec<u8>) -> PhpKey {
    if is_integer_key(&bytes)
        && let Some(i) = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|s| s.parse().ok())
    {
        return PhpKey::Int(i);
    }
    PhpKey::Str(bytes)
}

/// PHP truth of a header value read back from the array.
pub(crate) fn truthy(value: Option<&PhpValue>) -> bool {
    match value {
        None => false,
        Some(PhpValue::Str(s)) => bytes_truthy(s),
        Some(v) => !speedyspec_php_serialize::semantics::is_empty(v),
    }
}

//! The router's version: `wp_admin_router_version()`, `wp_admin_refresh_router_version()` and
//! `wp_admin_bump_router_version()` over the options, and the router's `get_fingerprint()`.
//!
//! The version changes when the registered pages, replacements or slots change structurally, so clients know to
//! drop their cached router data. Titles and labels are left out of the fingerprint: they are translated per user.
//!
//! A read-only request ([`ShellPorts::read_only`]: a read-only member's connection, or its per-request lock) never
//! writes (ruling P46): its version is derived from the fingerprint in memory, the first six characters of its MD5,
//! so it is the same on every request and every replica and still turns over when the structure changes. The stored
//! options are only a cache; a write that fails in a read-write request is still a 500.

use md5::{Digest, Md5};
use speedyspec_admin_contracts::{AdminContext, AdminError, AdminPage, PageData};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

use crate::ShellPorts;
use crate::errors::internal;

/// The option holding the version.
const VERSION_OPTION: &str = "wp_admin_router_version";
/// The option holding the fingerprint per admin context.
const FINGERPRINT_OPTION: &str = "wp_admin_router_fingerprint";

/// The bytes' MD5 as 32 lowercase hexadecimal characters (`md5()`).
pub(crate) fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A value read from the options, `false` when the read failed (`get_option()` answers `false` then).
fn option(ports: &ShellPorts, name: &str) -> Result<HookValue, AdminError> {
    ports
        .options
        .get_option(name, None)
        .map_err(|_| internal(ports))
}

/// `update_option( $name, $value, false )`: not autoloaded, only the router reads it.
fn update(ports: &ShellPorts, name: &str, value: HookValue) -> Result<(), AdminError> {
    ports
        .options
        .update_option(name, value, HookValue::Bool(false))
        .map(drop)
        .map_err(|_| internal(ports))
}

/// The option's value as a string, when it is one.
fn text(value: &HookValue) -> Option<String> {
    match &*value.read() {
        HookValue::Str(s) => Some(s.clone()),
        _ => None,
    }
}

/// `wp_admin_router_version()`: the stored six-character version, first set to the start of
/// `md5( 'wp_admin_router_version' )`. In a read-only request, the start of the fingerprint's MD5, with nothing read
/// or written.
pub(crate) fn router_version(ports: &ShellPorts, fingerprint: &str) -> Result<String, AdminError> {
    if (ports.read_only)() {
        return Ok(md5_hex(fingerprint.as_bytes())[..6].to_owned());
    }
    if let Some(version) = text(&option(ports, VERSION_OPTION)?).filter(|v| v.len() == 6) {
        return Ok(version);
    }
    let version = md5_hex(VERSION_OPTION.as_bytes())[..6].to_owned();
    update(ports, VERSION_OPTION, HookValue::Str(version.clone()))?;
    Ok(version)
}

/// How many `wp_generate_uuid4()` values a bump tries before it derives the version from the fingerprint.
const BUMP_TRIES: u32 = 8;

/// `wp_admin_bump_router_version()`: a new random version, never the current one. Bounded: should
/// `wp_generate_uuid4()` keep giving the same value (or fail, giving `""`), the version comes from the fingerprint and
/// a counter instead, which differ at once.
fn bump_router_version(ports: &ShellPorts, fingerprint: &str) -> Result<(), AdminError> {
    let current = text(&option(ports, VERSION_OPTION)?);
    let differs = |version: &String| current.as_deref() != Some(version.as_str());
    let random = (0..BUMP_TRIES)
        .map(|_| md5_hex(ports.helpers.uuid4().as_bytes())[..6].to_owned())
        .find(|v| differs(v));
    let version = random.unwrap_or_else(|| {
        (0u32..)
            .map(|i| md5_hex(format!("{fingerprint}:{i}").as_bytes())[..6].to_owned())
            .find(|v| differs(v))
            .expect("two different hashes")
    });
    update(ports, VERSION_OPTION, HookValue::Str(version))
}

/// `wp_admin_refresh_router_version( $fingerprint, $context )`: bumps the version when the context's stored
/// fingerprint differs; nothing is written when it is unchanged, nor in a read-only request.
pub(crate) fn refresh_router_version(
    ports: &ShellPorts,
    fingerprint: &str,
    context: AdminContext,
) -> Result<(), AdminError> {
    if (ports.read_only)() {
        return Ok(());
    }
    let stored = option(ports, FINGERPRINT_OPTION)?;
    let mut stored = match &*stored.read() {
        HookValue::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let key = Key::Str(context.as_str().to_owned());
    let entry = stored.iter_mut().find(|(k, _)| *k == key);
    match entry {
        Some((_, value)) if text(value).as_deref() == Some(fingerprint) => return Ok(()),
        Some((_, value)) => *value = HookValue::Str(fingerprint.to_owned()),
        None => stored.push((key, HookValue::Str(fingerprint.to_owned()))),
    }
    update(ports, FINGERPRINT_OPTION, HookValue::Array(stored))?;
    bump_router_version(ports, fingerprint)
}

/// A position as PHP stored it: an integer when it has no fraction.
fn number(n: f64) -> Value {
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 9.0e15 {
        Value::Int(n as i64)
    } else {
        Value::Float(n)
    }
}

/// `get_fingerprint()`: the MD5 of the pages' structural fields (path, component, module, capability, text domains,
/// script translations, whether there is data, legacy query arguments, menu parent and position), sorted by path,
/// with the winning replacements and the slots.
pub(crate) fn fingerprint(pages: &[AdminPage], replacements: &Value, slots: &Value) -> String {
    let mut structure: Vec<(&str, Value)> = pages
        .iter()
        .map(|page| {
            let strings = |list: &[String]| {
                Value::List(list.iter().map(|s| Value::from(s.as_str())).collect())
            };
            let legacy = Value::map(page.legacy_queries.iter().map(|(key, value)| {
                (
                    key.clone(),
                    value.as_deref().map_or(Value::Null, Value::from),
                )
            }));
            let menu = page.menu.as_ref().map_or(Value::Null, |menu| {
                Value::map([
                    (
                        "parent",
                        Value::from(menu.parent.as_ref().map_or("", |p| p.as_str())),
                    ),
                    ("position", menu.position.map_or(Value::Null, number)),
                ])
            });
            let fields = Value::map([
                ("component", Value::from(page.component.as_str())),
                ("module", Value::from(page.module.as_deref().unwrap_or(""))),
                ("capability", Value::from(page.capability.as_str())),
                ("text_domains", strings(&page.text_domains)),
                ("scripts", strings(&page.script_translations)),
                ("data", Value::Bool(!matches!(page.data, PageData::None))),
                ("legacy", legacy),
                ("menu", menu),
            ]);
            (page.path.as_str(), fields)
        })
        .collect();
    // `ksort()`: the paths are never numeric, so they compare as strings.
    structure.sort_by(|a, b| a.0.cmp(b.0));
    let structure = Value::map(structure);
    let all = Value::List(vec![structure, replacements.clone(), slots.clone()]);
    let mut json = String::new();
    php_json(&all, &mut json);
    md5_hex(json.as_bytes())
}

/// `wp_json_encode()` with its default flags, for the values a fingerprint holds: every array is PHP's, so an empty
/// map is `[]`; `/` is escaped and anything outside ASCII is `\uXXXX`.
pub(crate) fn php_json(value: &Value, out: &mut String) {
    match value {
        Value::Null | Value::DateTime(_) => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&f.to_string()),
        Value::String(s) => php_json_string(s, out),
        Value::Binary(b) => php_json_string(&String::from_utf8_lossy(b), out),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                php_json(item, out);
            }
            out.push(']');
        }
        Value::Map(map) if map.is_empty() => out.push_str("[]"),
        Value::Map(map) => {
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                php_json_string(key, out);
                out.push(':');
                php_json(item, out);
            }
            out.push('}');
        }
    }
}

fn php_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_as_php() {
        let mut out = String::new();
        php_json(
            &Value::List(vec![
                Value::map(Vec::<(String, Value)>::new()),
                Value::map([("a/b", Value::from("é\"")), ("n", Value::Null)]),
            ]),
            &mut out,
        );
        assert_eq!(out, r#"[[],{"a\/b":"\u00e9\"","n":null}]"#);
    }

    #[test]
    fn initial_version_is_md5_prefix() {
        assert_eq!(
            md5_hex(b"wp_admin_router_version"),
            "5f4840236052f2a087973ffcbd37ba78"
        );
    }
}

//! `ss-admin-api/v1/translations` (`WP_REST_Admin_Translations_Controller`): a text domain's translations as Jed
//! locale data, read from the language files WordPress loads, with the script translations of the scripts the
//! requested page lists merged in.
//!
//! Core's strings (`default`) come from `WP_LANG_DIR`; a plugin's or a theme's domain from the directory
//! [`TextDomainDirectories`] names (`$wp_textdomain_registry`). Files are read through [`TranslationFileReader`],
//! `.l10n.php` before `.mo`. With the text domain directories unbound, `default` and the public `wp-admin-site` are
//! still served (the latter from `WP_LANG_DIR`'s `plugins/` or `themes/`, as the registry looks it up there); any
//! other domain gets no entries and `unavailable: ["i18n"]`.
//!
//! Patterns: Ports and Adapters (files, directories, scripts and PHP's script loader are ports); the reference's
//! order (arguments, permission, files, scripts, entity tag).
//!
//! [`TextDomainDirectories`]: speedyspec_wp_i18n_contracts::TextDomainDirectories
//! [`TranslationFileReader`]: speedyspec_wp_i18n_contracts::TranslationFileReader

use std::fmt;
use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminReply, PlainRouteHandler, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_i18n_contracts::RawTranslations;
use speedyspec_wp_scripts_contracts::Dependencies;

use crate::errors::{
    InvalidParam, checked, internal, invalid_param_details, invalid_params_refused, missing_params,
    not_logged_in,
};
use crate::router::{area_exists, area_path};
use crate::router_version::{md5_hex, php_json};
use crate::session::{caller, param};
use crate::{PortsFactory, ShellPorts};

/// The text domain that may be requested without being signed in.
pub(crate) const PUBLIC_DOMAIN: &str = "wp-admin-site";

/// At most this many script handles.
const MAX_SCRIPTS: usize = 32;

/// The plural forms when no file names any.
const DEFAULT_PLURAL_FORMS: &str = "nplurals=2; plural=n != 1;";

/// `DOMAIN_PATTERN`.
static DOMAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_-]{1,64}$").unwrap());
/// `LOCALE_PATTERN`: hyphens are not part of a locale, so a locale cannot name another language file.
static LOCALE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[a-z]{2,3}(_[A-Z]{2})?(_[A-Za-z0-9]+)?$").unwrap());
/// `HANDLE_PATTERN`.
static HANDLE: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[A-Za-z0-9_.-]{1,64}$").unwrap());

/// `GET ss-admin-api/v1/translations`.
pub(crate) struct TranslationsRoute {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for TranslationsRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_item(&ports, call);
        checked(&ports, answer)
    }
}

/// The checked arguments.
struct Request {
    domain: String,
    locale: String,
    scripts: Vec<String>,
    path: Option<String>,
    context: AdminContext,
}

/// The entries merged so far: each original with its plural forms.
type Entries = IndexMap<Vec<u8>, Vec<Vec<u8>>>;

/// `get_item()`, after `get_item_permissions_check()`.
fn get_item(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let request = match arguments(ports, call) {
        Ok(request) => request,
        Err(reply) => return Ok(reply),
    };
    if request.domain != PUBLIC_DOMAIN && caller(call).is_none() {
        return Err(not_logged_in(ports));
    }
    // The page names which script translations it needs: without it, none would be.
    if !request.scripts.is_empty() && request.path.is_none() {
        return Ok(missing_params(ports, &["path"]));
    }
    let (domain, locale) = (request.domain.as_str(), request.locale.as_str());
    let mut unavailable: Vec<&'static str> = Vec::new();
    let mut headers: IndexMap<String, String> = IndexMap::new();
    let mut entries = Entries::new();
    for file in translation_files(ports, call, domain, locale, &mut unavailable)? {
        for (name, value) in &file.headers {
            headers.insert(name.clone(), value.clone());
        }
        for entry in &file.entries {
            let forms = file.value(entry).split(|b| *b == 0).map(<[u8]>::to_vec);
            entries.insert(file.key(entry).to_vec(), forms.collect());
        }
    }
    for handle in page_scripts(ports, &request) {
        let Some(scripts) = &ports.scripts else {
            unavailable.push("scripts");
            break;
        };
        for (original, forms) in script_entries(ports, scripts.as_ref(), &handle, domain, locale) {
            entries.insert(original, forms);
        }
    }

    let header = Value::map([
        ("domain", Value::from(domain)),
        ("lang", Value::from(locale)),
        (
            "plural-forms",
            Value::from(
                headers
                    .get("plural-forms")
                    .map_or(DEFAULT_PLURAL_FORMS, String::as_str),
            ),
        ),
    ]);
    let mut locale_data: IndexMap<String, Value> = IndexMap::new();
    locale_data.insert(String::new(), header);
    for (original, forms) in entries {
        if forms.iter().all(Vec::is_empty) {
            continue;
        }
        let forms = forms.iter().map(|f| Value::from(json_text(f))).collect();
        locale_data.insert(json_text(&original), Value::List(forms));
    }
    let mut data = Value::map([
        ("domain", Value::from(domain)),
        (
            "locale_data",
            Value::map([(domain, Value::Map(locale_data))]),
        ),
    ]);
    if !unavailable.is_empty() {
        data = with_unavailable(data, &unavailable);
    }

    let mut json = String::new();
    php_json(&data, &mut json);
    let etag = format!("\"{}\"", md5_hex(json.as_bytes()));
    let (status, body) = if etag_matches(call.header("if_none_match"), &etag) {
        (304, Value::Null)
    } else {
        (200, data)
    };
    Ok(AdminReply {
        status,
        body,
        headers: vec![("ETag".into(), etag)],
    })
}

/// The arguments as `has_valid_params()` then `sanitize_params()` check them: `domain` and `locale` required; the
/// validate callbacks of `domain`, `locale` and `scripts` (`false` is `Invalid parameter.`, all refused ones
/// together); then the schema types of `scripts`, `path` and `context`.
fn arguments(ports: &ShellPorts, call: &AdminCall) -> Result<Request, AdminReply> {
    let present = |name: &str| param(call, name).filter(|v| !matches!(v, Value::Null));
    let missing: Vec<&str> = ["domain", "locale"]
        .into_iter()
        .filter(|name| present(name).is_none())
        .collect();
    if !missing.is_empty() {
        return Err(missing_params(ports, &missing));
    }
    let text = |name: &str| match present(name) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let (domain, locale) = (text("domain"), text("locale"));
    let scripts = present("scripts");

    let mut refused = Vec::new();
    if !domain.as_deref().is_some_and(|d| DOMAIN.is_match(d)) {
        refused.push("domain");
    }
    if !locale.as_deref().is_some_and(|l| LOCALE.is_match(l)) {
        refused.push("locale");
    }
    if scripts.is_some_and(|v| !valid_scripts(v)) {
        refused.push("scripts");
    }
    let (Some(domain), Some(locale), true) = (domain, locale, refused.is_empty()) else {
        return Err(invalid_params_refused(ports, &refused));
    };

    let mut invalid: Vec<InvalidParam> = Vec::new();
    let scripts = match scripts.map(|v| string_array(ports, "scripts", v)) {
        None => Vec::new(),
        Some(Ok(list)) => list,
        Some(Err(refusal)) => {
            invalid.push(*refusal);
            Vec::new()
        }
    };
    let path = match present("path") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            invalid.push(not_of_type(ports, "path", "path", "string"));
            None
        }
    };
    let context = match present("context") {
        None => AdminContext::Site,
        Some(Value::String(s)) => AdminContext::parse(s).unwrap_or_else(|| {
            invalid.push(not_in_enum(ports, "context"));
            AdminContext::Site
        }),
        Some(_) => {
            invalid.push(not_of_type(ports, "context", "context", "string"));
            AdminContext::Site
        }
    };
    if !invalid.is_empty() {
        return Err(invalid_param_details(ports, &invalid));
    }
    Ok(Request {
        domain,
        locale,
        scripts,
        path,
        context,
    })
}

/// `validate_scripts()`: at most 32 handles (after `wp_parse_list()`), each a string matching `HANDLE_PATTERN`.
fn valid_scripts(value: &Value) -> bool {
    let list = parse_list(value);
    list.len() <= MAX_SCRIPTS
        && list
            .iter()
            .all(|item| matches!(item, Value::String(s) if HANDLE.is_match(s)))
}

/// `wp_parse_list()`: an array's scalar items; anything else split at commas and white space.
fn parse_list(value: &Value) -> Vec<Value> {
    let scalar = |v: &&Value| !matches!(v, Value::Null | Value::List(_) | Value::Map(_));
    match value {
        Value::List(items) => items.iter().filter(scalar).cloned().collect(),
        Value::Map(map) => map.values().filter(scalar).cloned().collect(),
        Value::String(s) => split_list(s),
        Value::Int(i) => split_list(&i.to_string()),
        Value::Float(f) => split_list(&f.to_string()),
        Value::Bool(b) => split_list(if *b { "1" } else { "" }),
        _ => Vec::new(),
    }
}

/// `preg_split( '/[\s,]+/', $s, -1, PREG_SPLIT_NO_EMPTY )`.
fn split_list(s: &str) -> Vec<Value> {
    s.split([',', ' ', '\t', '\n', '\r', '\x0b', '\x0c'])
        .filter(|part| !part.is_empty())
        .map(Value::from)
        .collect()
}

/// An `array` of `string`s, as `rest_parse_request_arg()` checks and sanitizes it.
fn string_array(
    ports: &ShellPorts,
    name: &str,
    value: &Value,
) -> Result<Vec<String>, Box<InvalidParam>> {
    let items: Vec<Value> = match value {
        Value::List(items) => items.clone(),
        Value::Map(map) if map.keys().all(|k| k.parse::<i64>().is_ok()) => {
            map.values().cloned().collect()
        }
        Value::Map(_) => return Err(Box::new(not_of_type(ports, name, name, "array"))),
        other => parse_list(other),
    };
    items
        .into_iter()
        .enumerate()
        .map(|(i, item)| match item {
            Value::String(s) => Ok(s),
            _ => Err(Box::new(not_of_type(
                ports,
                name,
                &format!("{name}[{i}]"),
                "string",
            ))),
        })
        .collect()
}

/// `rest_invalid_type` for the argument `name`: "`param` is not of type `kind`."
fn not_of_type(ports: &ShellPorts, name: &str, param: &str, kind: &str) -> InvalidParam {
    InvalidParam {
        name: name.to_owned(),
        code: "rest_invalid_type".into(),
        message: ports
            .helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", param, 1)
            .replacen("%2$s", kind, 1),
        data: Value::map([("param", Value::from(param))]),
    }
}

/// `rest_not_in_enum` for `context` (`site`, `network` or `user`, listed as `wp_sprintf_l()` lists them).
fn not_in_enum(ports: &ShellPorts, name: &str) -> InvalidParam {
    InvalidParam {
        name: name.to_owned(),
        code: "rest_not_in_enum".into(),
        message: ports
            .helpers
            .translate("%1$s is not one of %2$l.")
            .replacen("%1$s", name, 1)
            .replacen("%2$l", "site, network, and user", 1),
        data: Value::Null,
    }
}

/// `etag_matches()`: any of the header's comma-separated tags, weak ones (`W/`) included, or `*`.
fn etag_matches(header: Option<&str>, etag: &str) -> bool {
    let Some(header) = header.filter(|h| !h.is_empty()) else {
        return false;
    };
    header.split(',').any(|candidate| {
        // PHP's trim().
        let candidate = candidate.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']);
        let candidate = candidate.strip_prefix("W/").unwrap_or(candidate);
        candidate == "*" || candidate == etag
    })
}

/// `get_translation_files()`: the domain's files, in the order they are merged. `default` is core's (`{locale}`,
/// `admin-{locale}`, and `admin-network-{locale}` for a super admin on a network) in `WP_LANG_DIR`; any other domain
/// is in the directory the text domain directories name, its files named `{locale}` inside the active theme and
/// `{domain}-{locale}` elsewhere.
fn translation_files(
    ports: &ShellPorts,
    call: &AdminCall,
    domain: &str,
    locale: &str,
    unavailable: &mut Vec<&'static str>,
) -> Result<Vec<RawTranslations>, AdminError> {
    if domain == "default" {
        let mut basenames = vec![locale.to_owned(), format!("admin-{locale}")];
        if ports.multisite && is_super_admin(ports, call, unavailable)? {
            basenames.push(format!("admin-network-{locale}"));
        }
        let directory = trailingslashit(&ports.helpers.lang_dir());
        return Ok(read_files(ports, &directory, &basenames));
    }
    let directory = match &ports.text_domains {
        Some(directories) => directories
            .directory(domain, locale)
            .map_err(|_| internal(ports))?,
        None if domain == PUBLIC_DOMAIN => {
            // The registry's own look-up in `WP_LANG_DIR`, without its custom paths.
            let lang = trailingslashit(&ports.helpers.lang_dir());
            let basenames = [format!("{domain}-{locale}")];
            for kind in ["plugins", "themes"] {
                let files = read_files(ports, &format!("{lang}{kind}/"), &basenames);
                if !files.is_empty() {
                    return Ok(files);
                }
            }
            return Ok(Vec::new());
        }
        None => {
            unavailable.push("i18n");
            None
        }
    };
    let Some(directory) = directory.filter(|d| !d.is_empty() && d != "0") else {
        return Ok(Vec::new());
    };
    let directory = trailingslashit(&directory);
    // Themes with their language directory outside of WP_LANG_DIR have a different file name.
    let in_theme = [
        ports.helpers.template_directory(),
        ports.helpers.stylesheet_directory(),
    ]
    .iter()
    .any(|theme| directory.starts_with(&trailingslashit(theme)));
    let basename = if in_theme {
        locale.to_owned()
    } else {
        format!("{domain}-{locale}")
    };
    Ok(read_files(ports, &directory, &[basename]))
}

/// For each basename, its `.l10n.php` file, else its `.mo` file: the first that reads and parses.
fn read_files(ports: &ShellPorts, directory: &str, basenames: &[String]) -> Vec<RawTranslations> {
    basenames
        .iter()
        .filter_map(|basename| {
            [".l10n.php", ".mo"].iter().find_map(|extension| {
                let path = format!("{directory}{basename}{extension}");
                ports.translation_files.read(Path::new(&path)).ok()
            })
        })
        .collect()
}

/// `is_super_admin()` for the caller. Unbound capabilities say no, and `users` is unavailable.
fn is_super_admin(
    ports: &ShellPorts,
    call: &AdminCall,
    unavailable: &mut Vec<&'static str>,
) -> Result<bool, AdminError> {
    let Some(capabilities) = &ports.capabilities else {
        unavailable.push("users");
        return Ok(false);
    };
    let user = caller(call).map_or(0, |u| u.0);
    capabilities
        .is_super_admin(&PhpValue::Int(user))
        .map_err(|_| internal(ports))
}

/// `trailingslashit()`.
fn trailingslashit(path: &str) -> String {
    format!("{}/", path.trim_end_matches(['/', '\\']))
}

/// `get_page_scripts()`: the requested handles (once each, in the requested order) that the requested page lists in
/// its script translations; none when the area or the page does not exist.
fn page_scripts(ports: &ShellPorts, request: &Request) -> Vec<String> {
    let mut requested: Vec<&String> = Vec::new();
    for handle in &request.scripts {
        if !requested.contains(&handle) {
            requested.push(handle);
        }
    }
    if requested.is_empty() || !area_exists(ports, request.context) {
        return Vec::new();
    }
    let path = request.path.as_deref().unwrap_or("");
    let Some(page) = ports.pages.find(&area_path(path, request.context)) else {
        return Vec::new();
    };
    requested
        .into_iter()
        .filter(|handle| page.script_translations.contains(handle))
        .cloned()
        .collect()
}

/// `get_script_entries()`: a registered script's translations in the domain, as `load_script_textdomain()` finds them
/// for `locale`; nothing for a handle that is not registered or has none.
fn script_entries(
    ports: &ShellPorts,
    scripts: &dyn Dependencies,
    handle: &str,
    domain: &str,
    locale: &str,
) -> Vec<(Vec<u8>, Vec<Vec<u8>>)> {
    let Some(script) = scripts.registered(handle) else {
        return Vec::new();
    };
    // As load_script_textdomain() resolves the source.
    let content_url = scripts.content_url();
    let absolute = script.src.starts_with("//")
        || script.src.starts_with("http://")
        || script.src.starts_with("https://");
    let in_content =
        !content_url.is_empty() && content_url != "0" && script.src.starts_with(&content_url);
    let src = if absolute || in_content {
        script.src.clone()
    } else {
        format!("{}{}", scripts.base_url(), script.src)
    };
    let Some(json) =
        ports
            .helpers
            .script_textdomain(handle, &src, domain, &script.translations_path, locale)
    else {
        return Vec::new();
    };
    let Ok(Json::Array(data)) = serde_json::from_str::<Json>(&json) else {
        return Vec::new();
    };
    let Some(Json::Array(locale_data)) = data.get("locale_data") else {
        return Vec::new();
    };
    let Some((_, Json::Array(messages))) = locale_data.first() else {
        return Vec::new();
    };
    messages
        .iter()
        .filter(|(original, _)| !original.is_empty())
        .filter_map(|(original, translation)| match translation {
            Json::Array(forms) => Some((
                original.clone().into_bytes(),
                forms
                    .values()
                    .filter_map(|form| match form {
                        Json::Str(s) => Some(s.clone().into_bytes()),
                        _ => None,
                    })
                    .collect(),
            )),
            _ => None,
        })
        .collect()
}

/// A string as `wp_json_encode()` writes it: invalid UTF-8 becomes `?` (its `_wp_json_sanity_check()` pass).
fn json_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        out.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            out.push('?');
        }
    }
    out
}

/// A JSON value as `json_decode( $json, true )` gives it: objects and lists are PHP arrays, keyed in document order
/// (a repeated key keeps its first place and its last value).
enum Json {
    Other,
    Str(String),
    Array(IndexMap<String, Json>),
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Json, D::Error> {
        deserializer.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Json, E> {
        Ok(Json::Other)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Json, E> {
        Ok(Json::Other)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Json, E> {
        Ok(Json::Other)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Json, E> {
        Ok(Json::Other)
    }

    fn visit_unit<E>(self) -> Result<Json, E> {
        Ok(Json::Other)
    }

    fn visit_str<E>(self, s: &str) -> Result<Json, E> {
        Ok(Json::Str(s.to_owned()))
    }

    fn visit_string<E>(self, s: String) -> Result<Json, E> {
        Ok(Json::Str(s))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = IndexMap::new();
        while let Some(item) = seq.next_element::<Json>()? {
            items.insert(items.len().to_string(), item);
        }
        Ok(Json::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut items = IndexMap::new();
        while let Some((key, value)) = map.next_entry::<String, Json>()? {
            items.insert(key, value);
        }
        Ok(Json::Array(items))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_utf8_as_question_marks() {
        assert_eq!(json_text(b"a\xffb\xc3\xa9\xe2\x82"), "a?bé?");
    }

    #[test]
    fn json_keeps_document_order() {
        let Ok(Json::Array(map)) = serde_json::from_str::<Json>(r#"{"b":1,"a":[1,"x"],"b":"y"}"#)
        else {
            panic!("an object")
        };
        assert_eq!(map.keys().collect::<Vec<_>>(), ["b", "a"]);
        assert!(matches!(map.get("b"), Some(Json::Str(s)) if s == "y"));
    }

    #[test]
    fn trailing_slash() {
        assert_eq!(trailingslashit("/a/b//"), "/a/b/");
        assert_eq!(trailingslashit("/a\\"), "/a/");
    }

    #[test]
    fn etags() {
        assert!(etag_matches(Some("W/\"a\""), "\"a\""));
        assert!(!etag_matches(Some("w/\"a\""), "\"a\""));
        assert!(!etag_matches(None, "\"a\""));
    }
}

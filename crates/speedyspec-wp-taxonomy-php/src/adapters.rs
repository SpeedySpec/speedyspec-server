//! The taxonomy ports' default adapters over PHP, the registry source over `$wp_taxonomies`, and [`Resolved`], the
//! proxy that resolves a port from the container on every call.
//!
//! Each PHP adapter calls WordPress's function when it is declared and gives the spec's neutral answer otherwise
//! (English, nothing done, `false`, `null`, `array()`). An exception PHP throws inside one is kept ("parked") and
//! the port answers [`TaxonomyError::Thrown`]; the native function that called it rethrows the very exception
//! (`native::guarded`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use speedyspec_container::Container;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::semantics::{is_empty, is_integer_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_taxonomy_contracts::{
    Attachments, DefaultTerms, FieldRow, Formatting, Notices, RequestContext, RestControllers,
    Rewrite, Taxonomies, TaxonomyError, TaxonomyName, TaxonomyObject, TaxonomyState, ThemeSupports,
    Translator,
};

use crate::codec::{Thrown, from_php, from_php_plain, php, string, to_php};

thread_local! {
    /// The exception a port met, for the native function that called it to rethrow.
    static PARKED: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// Keeps the first exception a port met.
pub(crate) fn park(exception: Value) {
    PARKED.with(|p| {
        p.borrow_mut().get_or_insert(exception);
    });
}

/// Whether an exception is kept that the running native function has not rethrown yet.
pub(crate) fn is_parked() -> bool {
    PARKED.with(|p| p.borrow().is_some())
}

/// The kept exception, taken once.
pub(crate) fn take_parked() -> Option<Value> {
    PARKED.with(|p| p.borrow_mut().take())
}

/// Puts back the exception an outer native call kept, once a nested one has returned.
pub(crate) fn restore_parked(exception: Value) {
    PARKED.with(|p| *p.borrow_mut() = Some(exception));
}

/// An exception's class and message, as `get_class()` and `getMessage()` give them.
pub(crate) fn describe(exception: &Value) -> (String, String) {
    let text = |value: Result<Value, Thrown>| match value.map(|v| v.read().into_owned()) {
        Ok(Value::Str(s)) => s,
        Ok(Value::Bytes(b)) => String::from_utf8_lossy(&b).into_owned(),
        _ => String::new(),
    };
    let class = text(php("get_class", std::slice::from_ref(exception)));
    let message = text(crate::codec::method(exception, "getMessage", &[]));
    (class, message)
}

/// A PHP failure as the port's error: the exception is parked for the caller to rethrow.
pub(crate) fn failed(thrown: Thrown) -> TaxonomyError {
    match thrown.0 {
        Some(exception) => {
            let (class, message) = describe(&exception);
            park(exception);
            TaxonomyError::Thrown { class, message }
        }
        None => TaxonomyError::Thrown {
            class: "Error".into(),
            message: "PHP stopped while a taxonomy port ran".into(),
        },
    }
}

/// Calls a PHP function, the failure parked.
pub(crate) fn call(name: &str, args: &[Value]) -> Result<Value, TaxonomyError> {
    if is_parked() {
        return Err(TaxonomyError::Thrown {
            class: "Error".into(),
            message: "an earlier taxonomy port failed".into(),
        });
    }
    php(name, args)
        .map(|v| v.read().into_owned())
        .map_err(failed)
}

/// Calls one of the shim's helpers, the failure parked.
pub(crate) fn call_helper(name: &str, args: &[Value]) -> Result<Value, TaxonomyError> {
    call(&format!("{}{name}", crate::codec::HELPERS), args)
}

/// Whether PHP declares the function `name` (and nothing is parked).
pub(crate) fn exists(name: &str) -> bool {
    !is_parked()
        && matches!(
            php("function_exists", &[Value::Str(name.into())]).map(|v| v.read().into_owned()),
            Ok(Value::Bool(true))
        )
}

/// PHP's truth of a value.
pub(crate) fn truthy(value: &Value) -> bool {
    match from_php(value) {
        Ok(PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }) => true,
        Ok(v) => !is_empty(&v),
        Err(_) => false,
    }
}

fn bytes(value: &[u8]) -> Value {
    string(value)
}

fn php_value(value: &PhpValue) -> Result<Value, TaxonomyError> {
    to_php(value).map_err(failed)
}

fn rust_value(value: &Value) -> Result<PhpValue, TaxonomyError> {
    from_php_plain(value).map_err(failed)
}

/// A registry key as PHP holds it.
pub(crate) fn key_value(key: &PhpKey) -> Value {
    match key {
        PhpKey::Int(i) => Value::Int(*i),
        PhpKey::Str(s) => string(s),
    }
}

/// `$wp_taxonomies`, read live (the registry source during a PHP request).
pub struct PhpTaxonomies;

impl PhpTaxonomies {
    fn name_of(key: &PhpValue) -> TaxonomyName {
        TaxonomyName::new(to_php_string(key))
    }
}

impl Taxonomies for PhpTaxonomies {
    fn taxonomy(&self, name: &[u8]) -> Result<Option<TaxonomyObject>, TaxonomyError> {
        let key = if is_integer_key(name) {
            std::str::from_utf8(name)
                .ok()
                .and_then(|s| s.parse().ok())
                .map(Value::Int)
        } else {
            None
        }
        .unwrap_or_else(|| bytes(name));
        let found = call_helper("lookup", &[key])?;
        Ok(match rust_value(&found)? {
            PhpValue::Array(props) => Some(TaxonomyObject {
                name: TaxonomyName::new(name),
                state: TaxonomyState::from_properties(props),
            }),
            _ => None,
        })
    }

    fn taxonomies(&self) -> Result<Vec<TaxonomyObject>, TaxonomyError> {
        let all = rust_value(&call_helper("everything", &[])?)?;
        let PhpValue::Array(rows) = all else {
            return Ok(Vec::new());
        };
        Ok(rows
            .into_iter()
            .map(|(key, props)| TaxonomyObject {
                name: TaxonomyName::from_key(&key),
                state: TaxonomyState::from_properties(match props {
                    PhpValue::Array(p) => p,
                    _ => Vec::new(),
                }),
            })
            .collect())
    }

    fn exists(&self, name: &[u8]) -> Result<bool, TaxonomyError> {
        Ok(truthy(&call_helper("has", &[bytes(name)])?))
    }

    fn field(&self, name: &[u8], field: &str) -> Result<Option<PhpValue>, TaxonomyError> {
        let found = rust_value(&call_helper(
            "field_of",
            &[bytes(name), Value::Str(field.into())],
        )?)?;
        Ok(match found {
            PhpValue::Array(set) => set.into_iter().next().map(|(_, v)| v),
            _ => None,
        })
    }

    fn fields(&self, fields: &[&str]) -> Result<Vec<FieldRow>, TaxonomyError> {
        let names = Value::Array(
            fields
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    (
                        speedyspec_php_ext::Key::Int(i as i64),
                        Value::Str((*f).into()),
                    )
                })
                .collect(),
        );
        let rows = rust_value(&call_helper("fields", &[names])?)?;
        let PhpValue::Array(rows) = rows else {
            return Ok(Vec::new());
        };
        Ok(rows
            .into_iter()
            .map(|(_, row)| {
                let PhpValue::Array(pair) = row else {
                    return (TaxonomyName::new(Vec::new()), Vec::new());
                };
                let mut pair = pair.into_iter().map(|(_, v)| v);
                let name = Self::name_of(&pair.next().unwrap_or(PhpValue::Null));
                let values = match pair.next() {
                    Some(PhpValue::Array(values)) => values
                        .into_iter()
                        .map(|(_, v)| match v {
                            PhpValue::Array(set) => set.into_iter().next().map(|(_, v)| v),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                (name, values)
            })
            .collect())
    }
}

/// `__()` and `_x()`; WordPress's English when l10n.php is not loaded.
pub struct PhpTranslator;

impl Translator for PhpTranslator {
    fn translate(&self, text: &str, context: Option<&str>) -> String {
        let answer = match context {
            Some(context) if exists("_x") => {
                call("_x", &[Value::Str(text.into()), Value::Str(context.into())])
            }
            None if exists("__") => call("__", &[Value::Str(text.into())]),
            _ => return text.to_string(),
        };
        match answer {
            Ok(value) => String::from_utf8_lossy(&to_php_string(
                &rust_value(&value).unwrap_or(PhpValue::Null),
            ))
            .into_owned(),
            Err(_) => text.to_string(),
        }
    }
}

/// `wp_parse_args()`, `sanitize_title_with_dashes()` and `sanitize_title()`.
pub struct PhpFormatting;

impl Formatting for PhpFormatting {
    fn parse_args(&self, value: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, TaxonomyError> {
        let parsed = if exists("wp_parse_args") {
            rust_value(&call("wp_parse_args", &[php_value(value)?])?)?
        } else {
            // functions.php is not loaded: wp_parse_args()' own steps, with PHP's parse_str().
            match value {
                PhpValue::Array(_) => value.clone(),
                PhpValue::Object { properties, .. } => PhpValue::Array(properties.clone()),
                other => {
                    let text = php_value(&PhpValue::Str(to_php_string(other)))?;
                    rust_value(&call_helper("parse_str", &[text])?)?
                }
            }
        };
        Ok(match parsed {
            PhpValue::Array(items) => items,
            _ => Vec::new(),
        })
    }

    fn sanitize_title_with_dashes(&self, title: &[u8]) -> Vec<u8> {
        if !exists("sanitize_title_with_dashes") {
            return title.to_vec();
        }
        match call("sanitize_title_with_dashes", &[bytes(title)]).and_then(|v| rust_value(&v)) {
            Ok(v) => to_php_string(&v),
            Err(_) => title.to_vec(),
        }
    }

    fn sanitize_title(&self, title: &[u8]) -> Result<Vec<u8>, TaxonomyError> {
        if !exists("sanitize_title") {
            return Ok(title.to_vec());
        }
        Ok(to_php_string(&rust_value(&call(
            "sanitize_title",
            &[bytes(title)],
        )?)?))
    }
}

/// `_doing_it_wrong()`; nothing when it is not declared.
pub struct PhpNotices;

impl Notices for PhpNotices {
    fn doing_it_wrong(&self, function: &str, message: &str, version: &str) {
        if exists("_doing_it_wrong") {
            let _ = call(
                "_doing_it_wrong",
                &[
                    Value::Str(function.into()),
                    Value::Str(message.into()),
                    Value::Str(version.into()),
                ],
            );
        }
    }
}

/// `is_admin()`; `false` when it is not declared.
pub struct PhpRequestContext;

impl RequestContext for PhpRequestContext {
    fn is_admin(&self) -> bool {
        exists("is_admin") && call("is_admin", &[]).is_ok_and(|v| truthy(&v))
    }
}

/// The rewrite functions (native where the rewrite area declares them) and `$wp`'s query vars.
pub struct PhpRewrite;

impl PhpRewrite {
    fn function(&self, name: &str, args: &[Value]) -> Result<(), TaxonomyError> {
        if exists(name) {
            call(name, args)?;
        }
        Ok(())
    }
}

impl Rewrite for PhpRewrite {
    fn add_query_var(&self, query_var: &PhpValue) -> Result<(), TaxonomyError> {
        call_helper("add_query_var", &[php_value(query_var)?]).map(|_| ())
    }

    fn remove_query_var(&self, query_var: &PhpValue) -> Result<(), TaxonomyError> {
        call_helper("remove_query_var", &[php_value(query_var)?]).map(|_| ())
    }

    fn add_rewrite_tag(&self, tag: &[u8], regex: &[u8], query: &[u8]) -> Result<(), TaxonomyError> {
        self.function("add_rewrite_tag", &[bytes(tag), bytes(regex), bytes(query)])
    }

    fn add_permastruct(
        &self,
        name: &[u8],
        structure: &[u8],
        args: &PhpValue,
    ) -> Result<(), TaxonomyError> {
        self.function(
            "add_permastruct",
            &[bytes(name), bytes(structure), php_value(args)?],
        )
    }

    fn remove_rewrite_tag(&self, tag: &[u8]) -> Result<(), TaxonomyError> {
        self.function("remove_rewrite_tag", &[bytes(tag)])
    }

    fn remove_permastruct(&self, name: &[u8]) -> Result<(), TaxonomyError> {
        self.function("remove_permastruct", &[bytes(name)])
    }

    fn using_index_permalinks(&self) -> Result<bool, TaxonomyError> {
        Ok(truthy(&call_helper("using_index_permalinks", &[])?))
    }
}

/// `get_rest_controller()`' steps after its class choice, in PHP (the classes and the object are PHP's).
pub struct PhpRestControllers;

impl RestControllers for PhpRestControllers {
    fn controller(&self, taxonomy: &HookValue, class: &[u8]) -> Result<HookValue, TaxonomyError> {
        call_helper("rest_controller", &[taxonomy.clone(), bytes(class)])
    }
}

/// `current_theme_supports()`; `false` when it is not declared.
pub struct PhpThemeSupports;

impl ThemeSupports for PhpThemeSupports {
    fn current_theme_supports(&self, feature: &str) -> Result<bool, TaxonomyError> {
        if !exists("current_theme_supports") {
            return Ok(false);
        }
        Ok(truthy(&call(
            "current_theme_supports",
            &[Value::Str(feature.into())],
        )?))
    }
}

/// `term_exists()` and `wp_insert_term()`; no term when they are not declared.
pub struct PhpDefaultTerms;

impl DefaultTerms for PhpDefaultTerms {
    fn term_exists(
        &self,
        name: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<Option<PhpValue>, TaxonomyError> {
        if !exists("term_exists") {
            return Ok(None);
        }
        let term = call("term_exists", &[php_value(name)?, bytes(taxonomy)])?;
        if !truthy(&term) {
            return Ok(None);
        }
        Ok(Some(rust_value(&call_helper("term_id", &[term])?)?))
    }

    fn insert_term(
        &self,
        name: &PhpValue,
        taxonomy: &[u8],
        slug: &[u8],
        description: &PhpValue,
    ) -> Result<Option<PhpValue>, TaxonomyError> {
        if !exists("wp_insert_term") {
            return Ok(None);
        }
        let args = PhpValue::Array(vec![
            (PhpKey::Str(b"slug".to_vec()), PhpValue::Str(slug.to_vec())),
            (PhpKey::Str(b"description".to_vec()), description.clone()),
        ]);
        let term = call(
            "wp_insert_term",
            &[php_value(name)?, bytes(taxonomy), php_value(&args)?],
        )?;
        if truthy(&call("is_wp_error", std::slice::from_ref(&term))?) {
            return Ok(None);
        }
        Ok(Some(rust_value(&call_helper("term_id", &[term])?)?))
    }
}

/// `get_attachment_taxonomies()`; `array()` when it is not declared.
pub struct PhpAttachments;

impl Attachments for PhpAttachments {
    fn attachment_taxonomies(
        &self,
        attachment: &HookValue,
        output: &PhpValue,
    ) -> Result<HookValue, TaxonomyError> {
        if !exists("get_attachment_taxonomies") {
            return Ok(Value::Array(Vec::new()));
        }
        call(
            "get_attachment_taxonomies",
            &[attachment.clone(), php_value(output)?],
        )
    }
}

/// A port resolved from the container on every call (Proxy), so a binding made later (from PHP too) is the one
/// used; the default adapter when the container is gone or the binding fails.
pub struct Resolved<P: ?Sized + 'static> {
    container: Weak<Container>,
    key: &'static str,
    fallback: Rc<P>,
}

impl<P: ?Sized + 'static> Resolved<P> {
    /// The port bound at `key`, with `fallback` bound there as its default.
    pub fn bind(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        let default = fallback.clone();
        container.bind_port::<P>(key, move |_, _| Ok(default.clone()));
        Resolved {
            container: Rc::downgrade(container),
            key,
            fallback,
        }
    }

    fn port(&self) -> Rc<P> {
        self.container
            .upgrade()
            .and_then(|c| c.make_port::<P>(self.key).ok())
            .unwrap_or_else(|| self.fallback.clone())
    }
}

impl Taxonomies for Resolved<dyn Taxonomies> {
    fn taxonomy(&self, name: &[u8]) -> Result<Option<TaxonomyObject>, TaxonomyError> {
        self.port().taxonomy(name)
    }

    fn taxonomies(&self) -> Result<Vec<TaxonomyObject>, TaxonomyError> {
        self.port().taxonomies()
    }

    fn exists(&self, name: &[u8]) -> Result<bool, TaxonomyError> {
        self.port().exists(name)
    }

    fn field(&self, name: &[u8], field: &str) -> Result<Option<PhpValue>, TaxonomyError> {
        self.port().field(name, field)
    }

    fn fields(&self, fields: &[&str]) -> Result<Vec<FieldRow>, TaxonomyError> {
        self.port().fields(fields)
    }
}

impl Translator for Resolved<dyn Translator> {
    fn translate(&self, text: &str, context: Option<&str>) -> String {
        self.port().translate(text, context)
    }
}

impl Formatting for Resolved<dyn Formatting> {
    fn parse_args(&self, value: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, TaxonomyError> {
        self.port().parse_args(value)
    }

    fn sanitize_title_with_dashes(&self, title: &[u8]) -> Vec<u8> {
        self.port().sanitize_title_with_dashes(title)
    }

    fn sanitize_title(&self, title: &[u8]) -> Result<Vec<u8>, TaxonomyError> {
        self.port().sanitize_title(title)
    }
}

impl Notices for Resolved<dyn Notices> {
    fn doing_it_wrong(&self, function: &str, message: &str, version: &str) {
        self.port().doing_it_wrong(function, message, version)
    }
}

impl RequestContext for Resolved<dyn RequestContext> {
    fn is_admin(&self) -> bool {
        self.port().is_admin()
    }
}

impl Rewrite for Resolved<dyn Rewrite> {
    fn add_query_var(&self, query_var: &PhpValue) -> Result<(), TaxonomyError> {
        self.port().add_query_var(query_var)
    }

    fn remove_query_var(&self, query_var: &PhpValue) -> Result<(), TaxonomyError> {
        self.port().remove_query_var(query_var)
    }

    fn add_rewrite_tag(&self, tag: &[u8], regex: &[u8], query: &[u8]) -> Result<(), TaxonomyError> {
        self.port().add_rewrite_tag(tag, regex, query)
    }

    fn add_permastruct(
        &self,
        name: &[u8],
        structure: &[u8],
        args: &PhpValue,
    ) -> Result<(), TaxonomyError> {
        self.port().add_permastruct(name, structure, args)
    }

    fn remove_rewrite_tag(&self, tag: &[u8]) -> Result<(), TaxonomyError> {
        self.port().remove_rewrite_tag(tag)
    }

    fn remove_permastruct(&self, name: &[u8]) -> Result<(), TaxonomyError> {
        self.port().remove_permastruct(name)
    }

    fn using_index_permalinks(&self) -> Result<bool, TaxonomyError> {
        self.port().using_index_permalinks()
    }
}

impl RestControllers for Resolved<dyn RestControllers> {
    fn controller(&self, taxonomy: &HookValue, class: &[u8]) -> Result<HookValue, TaxonomyError> {
        self.port().controller(taxonomy, class)
    }
}

impl ThemeSupports for Resolved<dyn ThemeSupports> {
    fn current_theme_supports(&self, feature: &str) -> Result<bool, TaxonomyError> {
        self.port().current_theme_supports(feature)
    }
}

impl DefaultTerms for Resolved<dyn DefaultTerms> {
    fn term_exists(
        &self,
        name: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<Option<PhpValue>, TaxonomyError> {
        self.port().term_exists(name, taxonomy)
    }

    fn insert_term(
        &self,
        name: &PhpValue,
        taxonomy: &[u8],
        slug: &[u8],
        description: &PhpValue,
    ) -> Result<Option<PhpValue>, TaxonomyError> {
        self.port().insert_term(name, taxonomy, slug, description)
    }
}

impl Attachments for Resolved<dyn Attachments> {
    fn attachment_taxonomies(
        &self,
        attachment: &HookValue,
        output: &PhpValue,
    ) -> Result<HookValue, TaxonomyError> {
        self.port().attachment_taxonomies(attachment, output)
    }
}

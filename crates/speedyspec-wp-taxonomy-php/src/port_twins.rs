//! The PHP twins of the taxonomy ports, and [`PhpBound`], the adapter that makes a PHP implementation of any of
//! them the Rust port.
//!
//! `#[php_port]` declares each interface at the start of every request. A PHP object implementing one, bound in the
//! container at the port's key (the contracts' keys), replaces the default binding for the request. Values cross as
//! PHP holds them; "nothing" is `null` or `false`. An exception the object throws is parked and reaches the caller
//! as the same object.
//!
//! Patterns: Adapter ([`PhpBound`] for every port), Bridge (one adapter type, one twin per port).

#![allow(missing_docs)]

use std::rc::Rc;

use speedyspec_php_ext::{Key, PhpObject, PortError, Value, php_port};
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_taxonomy_contracts::{
    Attachments, DefaultTerms, FieldRow, Formatting, Notices, RequestContext, RestControllers,
    Rewrite, Taxonomies, TaxonomyError, TaxonomyName, TaxonomyObject, TaxonomyState, ThemeSupports,
    Translator,
};

use crate::adapters::failed;
use crate::codec::{Thrown, from_php, string, to_php};

/// The registry source's twin: `taxonomy()` answers the object or `null`/`false`, `taxonomies()` every object by
/// name.
#[php_port(name = "SpeedySpec\\WpTaxonomy\\Taxonomies")]
pub trait TaxonomiesTwin {
    fn taxonomy(&self, name: Value) -> Result<Value, PortError>;
    fn taxonomies(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\Translator")]
pub trait TranslatorTwin {
    fn translate(&self, text: Value, context: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\Formatting")]
pub trait FormattingTwin {
    fn parse_args(&self, value: Value) -> Result<Value, PortError>;
    fn sanitize_title_with_dashes(&self, title: Value) -> Result<Value, PortError>;
    fn sanitize_title(&self, title: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\Notices")]
pub trait NoticesTwin {
    fn doing_it_wrong(
        &self,
        function: Value,
        message: Value,
        version: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\RequestContext")]
pub trait RequestContextTwin {
    fn is_admin(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\Rewrite")]
pub trait RewriteTwin {
    fn add_query_var(&self, query_var: Value) -> Result<Value, PortError>;
    fn remove_query_var(&self, query_var: Value) -> Result<Value, PortError>;
    fn add_rewrite_tag(&self, tag: Value, regex: Value, query: Value) -> Result<Value, PortError>;
    fn add_permastruct(
        &self,
        name: Value,
        structure: Value,
        args: Value,
    ) -> Result<Value, PortError>;
    fn remove_rewrite_tag(&self, tag: Value) -> Result<Value, PortError>;
    fn remove_permastruct(&self, name: Value) -> Result<Value, PortError>;
    fn using_index_permalinks(&self) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\RestControllers")]
pub trait RestControllersTwin {
    fn controller(&self, taxonomy: Value, class: Value) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\ThemeSupports")]
pub trait ThemeSupportsTwin {
    fn current_theme_supports(&self, feature: Value) -> Result<Value, PortError>;
}

/// `term_exists()` and `insert_term()` answer the `term_id`, or `null` for none.
#[php_port(name = "SpeedySpec\\WpTaxonomy\\DefaultTerms")]
pub trait DefaultTermsTwin {
    fn term_exists(&self, name: Value, taxonomy: Value) -> Result<Value, PortError>;
    fn insert_term(
        &self,
        name: Value,
        taxonomy: Value,
        slug: Value,
        description: Value,
    ) -> Result<Value, PortError>;
}

#[php_port(name = "SpeedySpec\\WpTaxonomy\\Attachments")]
pub trait AttachmentsTwin {
    fn attachment_taxonomies(&self, attachment: Value, output: Value) -> Result<Value, PortError>;
}

/// A PHP object bound at a taxonomy port's key, as that port.
pub struct PhpBound(PhpObject);

impl PhpBound {
    pub fn new(object: PhpObject) -> PhpBound {
        PhpBound(object)
    }

    fn raw(&self, method: &str, args: Vec<Value>) -> Result<Value, TaxonomyError> {
        let callable = Value::Array(vec![
            (Key::Int(0), self.0.value().clone()),
            (Key::Int(1), Value::Str(method.to_owned())),
        ]);
        speedyspec_php::call_catching(&callable, &args)
            .map(|v| v.read().into_owned())
            .map_err(|failure| failed(Thrown(failure.exception)))
    }

    fn call(&self, method: &str, args: Vec<Value>) -> Result<PhpValue, TaxonomyError> {
        let answer = self.raw(method, args)?;
        from_php(&answer).map_err(failed)
    }

    fn none(&self, method: &str, args: Vec<Value>) -> Result<(), TaxonomyError> {
        self.raw(method, args).map(|_| ())
    }

    fn yes(&self, method: &str, args: Vec<Value>) -> Result<bool, TaxonomyError> {
        Ok(!is_empty(&self.call(method, args)?))
    }

    fn maybe(&self, method: &str, args: Vec<Value>) -> Result<Option<PhpValue>, TaxonomyError> {
        Ok(match self.call(method, args)? {
            PhpValue::Null | PhpValue::Bool(false) => None,
            other => Some(other),
        })
    }
}

fn bytes(value: &[u8]) -> Value {
    string(value)
}

fn php(value: &PhpValue) -> Result<Value, TaxonomyError> {
    to_php(value).map_err(failed)
}

fn object_of(name: TaxonomyName, value: PhpValue) -> Option<TaxonomyObject> {
    match value {
        PhpValue::Object { properties, .. } | PhpValue::Array(properties) => Some(TaxonomyObject {
            name,
            state: TaxonomyState::from_properties(properties),
        }),
        PhpValue::Custom { .. } => Some(TaxonomyObject {
            name,
            state: TaxonomyState::default(),
        }),
        _ => None,
    }
}

impl Taxonomies for PhpBound {
    fn taxonomy(&self, name: &[u8]) -> Result<Option<TaxonomyObject>, TaxonomyError> {
        let found = self.raw("taxonomy", vec![bytes(name)])?;
        let vars = crate::adapters::call_helper("vars_or_false", &[found])?;
        Ok(object_of(
            TaxonomyName::new(name),
            from_php(&vars).map_err(failed)?,
        ))
    }

    fn taxonomies(&self) -> Result<Vec<TaxonomyObject>, TaxonomyError> {
        let all = self.raw("taxonomies", Vec::new())?;
        let vars = crate::adapters::call_helper("vars_of_each", &[all])?;
        let PhpValue::Array(items) = from_php(&vars).map_err(failed)? else {
            return Ok(Vec::new());
        };
        Ok(items
            .into_iter()
            .filter_map(|(key, value)| object_of(TaxonomyName::from_key(&key), value))
            .collect())
    }

    fn exists(&self, name: &[u8]) -> Result<bool, TaxonomyError> {
        Ok(self.taxonomy(name)?.is_some())
    }

    fn field(&self, name: &[u8], field: &str) -> Result<Option<PhpValue>, TaxonomyError> {
        Ok(self
            .taxonomy(name)?
            .and_then(|t| t.state.get(field.as_bytes()).cloned())
            .filter(|v| *v != PhpValue::Null))
    }

    fn fields(&self, fields: &[&str]) -> Result<Vec<FieldRow>, TaxonomyError> {
        Ok(self
            .taxonomies()?
            .into_iter()
            .map(|t| {
                let values = fields
                    .iter()
                    .map(|f| {
                        t.state
                            .get(f.as_bytes())
                            .filter(|v| **v != PhpValue::Null)
                            .cloned()
                    })
                    .collect();
                (t.name, values)
            })
            .collect())
    }
}

impl Translator for PhpBound {
    fn translate(&self, text: &str, context: Option<&str>) -> String {
        let context = context.map_or(Value::Null, |c| Value::Str(c.into()));
        match self.call("translate", vec![Value::Str(text.into()), context]) {
            Ok(answer) => String::from_utf8_lossy(&to_php_string(&answer)).into_owned(),
            Err(_) => text.to_string(),
        }
    }
}

impl Formatting for PhpBound {
    fn parse_args(&self, value: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, TaxonomyError> {
        Ok(match self.call("parse_args", vec![php(value)?])? {
            PhpValue::Array(items) => items,
            _ => Vec::new(),
        })
    }

    fn sanitize_title_with_dashes(&self, title: &[u8]) -> Vec<u8> {
        self.call("sanitize_title_with_dashes", vec![bytes(title)])
            .map(|v| to_php_string(&v))
            .unwrap_or_else(|_| title.to_vec())
    }

    fn sanitize_title(&self, title: &[u8]) -> Result<Vec<u8>, TaxonomyError> {
        Ok(to_php_string(
            &self.call("sanitize_title", vec![bytes(title)])?,
        ))
    }
}

impl Notices for PhpBound {
    fn doing_it_wrong(&self, function: &str, message: &str, version: &str) {
        let _ = self.none(
            "doing_it_wrong",
            vec![
                Value::Str(function.into()),
                Value::Str(message.into()),
                Value::Str(version.into()),
            ],
        );
    }
}

impl RequestContext for PhpBound {
    fn is_admin(&self) -> bool {
        self.yes("is_admin", Vec::new()).unwrap_or(false)
    }
}

impl Rewrite for PhpBound {
    fn add_query_var(&self, query_var: &PhpValue) -> Result<(), TaxonomyError> {
        self.none("add_query_var", vec![php(query_var)?])
    }

    fn remove_query_var(&self, query_var: &PhpValue) -> Result<(), TaxonomyError> {
        self.none("remove_query_var", vec![php(query_var)?])
    }

    fn add_rewrite_tag(&self, tag: &[u8], regex: &[u8], query: &[u8]) -> Result<(), TaxonomyError> {
        self.none(
            "add_rewrite_tag",
            vec![bytes(tag), bytes(regex), bytes(query)],
        )
    }

    fn add_permastruct(
        &self,
        name: &[u8],
        structure: &[u8],
        args: &PhpValue,
    ) -> Result<(), TaxonomyError> {
        self.none(
            "add_permastruct",
            vec![bytes(name), bytes(structure), php(args)?],
        )
    }

    fn remove_rewrite_tag(&self, tag: &[u8]) -> Result<(), TaxonomyError> {
        self.none("remove_rewrite_tag", vec![bytes(tag)])
    }

    fn remove_permastruct(&self, name: &[u8]) -> Result<(), TaxonomyError> {
        self.none("remove_permastruct", vec![bytes(name)])
    }

    fn using_index_permalinks(&self) -> Result<bool, TaxonomyError> {
        self.yes("using_index_permalinks", Vec::new())
    }
}

impl RestControllers for PhpBound {
    fn controller(&self, taxonomy: &HookValue, class: &[u8]) -> Result<HookValue, TaxonomyError> {
        self.raw("controller", vec![taxonomy.clone(), bytes(class)])
    }
}

impl ThemeSupports for PhpBound {
    fn current_theme_supports(&self, feature: &str) -> Result<bool, TaxonomyError> {
        self.yes("current_theme_supports", vec![Value::Str(feature.into())])
    }
}

impl DefaultTerms for PhpBound {
    fn term_exists(
        &self,
        name: &PhpValue,
        taxonomy: &[u8],
    ) -> Result<Option<PhpValue>, TaxonomyError> {
        self.maybe("term_exists", vec![php(name)?, bytes(taxonomy)])
    }

    fn insert_term(
        &self,
        name: &PhpValue,
        taxonomy: &[u8],
        slug: &[u8],
        description: &PhpValue,
    ) -> Result<Option<PhpValue>, TaxonomyError> {
        self.maybe(
            "insert_term",
            vec![php(name)?, bytes(taxonomy), bytes(slug), php(description)?],
        )
    }
}

impl Attachments for PhpBound {
    fn attachment_taxonomies(
        &self,
        attachment: &HookValue,
        output: &PhpValue,
    ) -> Result<HookValue, TaxonomyError> {
        self.raw(
            "attachment_taxonomies",
            vec![attachment.clone(), php(output)?],
        )
    }
}

/// The twins' adapters for the container ports.
pub(crate) fn taxonomies(object: PhpObject) -> Rc<dyn Taxonomies> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn translator(object: PhpObject) -> Rc<dyn Translator> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn formatting(object: PhpObject) -> Rc<dyn Formatting> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn notices(object: PhpObject) -> Rc<dyn Notices> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn request_context(object: PhpObject) -> Rc<dyn RequestContext> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn rewrite(object: PhpObject) -> Rc<dyn Rewrite> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn rest_controllers(object: PhpObject) -> Rc<dyn RestControllers> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn theme_supports(object: PhpObject) -> Rc<dyn ThemeSupports> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn default_terms(object: PhpObject) -> Rc<dyn DefaultTerms> {
    Rc::new(PhpBound::new(object))
}

pub(crate) fn attachments(object: PhpObject) -> Rc<dyn Attachments> {
    Rc::new(PhpBound::new(object))
}

//! The registry reads, over any registry source (Facade): `get_taxonomies()`, `get_object_taxonomies()`,
//! `taxonomy_exists()`, `is_taxonomy_hierarchical()` and `is_taxonomy_viewable()` (taxonomy.php, WordPress
//! 7.2-RC2). They answer taxonomy names; the PHP natives answer the live objects for them.

use speedyspec_php_serialize::semantics::key_to_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{Taxonomies, TaxonomyError, TaxonomyName};

use crate::{filter_operator, matching, object_taxonomies};

/// The reads over one registry source.
pub struct TaxonomyReader<'a> {
    source: &'a dyn Taxonomies,
}

impl<'a> TaxonomyReader<'a> {
    /// The reads over `source`.
    pub fn new(source: &'a dyn Taxonomies) -> Self {
        Self { source }
    }

    /// `get_taxonomies( $args, …, $operator )`' names, in registration order. Only the properties `args` names are
    /// read.
    pub fn list(
        &self,
        args: &[(PhpKey, PhpValue)],
        op: &PhpValue,
    ) -> Result<Vec<TaxonomyName>, TaxonomyError> {
        let names: Vec<String> = args.iter().map(|(k, _)| key_to_string(k)).collect();
        let fields: Vec<&str> = names.iter().map(String::as_str).collect();
        let rows = self.source.fields(&fields)?;
        Ok(matching(&rows, args, filter_operator(op)))
    }

    /// `get_object_taxonomies( $object_type )`' names for types already cast with `(array)`.
    pub fn object_taxonomies(
        &self,
        object_types: &[PhpValue],
    ) -> Result<Vec<TaxonomyName>, TaxonomyError> {
        let rows = self.source.fields(&["object_type"])?;
        Ok(object_taxonomies(&rows, object_types))
    }

    /// `taxonomy_exists( $taxonomy )`: `is_string()` and registered, without reading the object.
    pub fn exists(&self, name: &PhpValue) -> Result<bool, TaxonomyError> {
        match name {
            PhpValue::Str(bytes) => self.source.exists(bytes),
            _ => Ok(false),
        }
    }

    /// `get_taxonomy( $taxonomy )->$field`, `None` where `get_taxonomy()` answers `false`; the property alone is read.
    fn property(&self, name: &PhpValue, field: &str) -> Result<Option<PhpValue>, TaxonomyError> {
        match name {
            PhpValue::Str(bytes) if self.source.exists(bytes)? => Ok(Some(
                self.source.field(bytes, field)?.unwrap_or(PhpValue::Null),
            )),
            _ => Ok(None),
        }
    }

    /// `is_taxonomy_hierarchical( $taxonomy )`: the property as stored (WordPress does not cast it), `false` for an
    /// unregistered taxonomy.
    pub fn is_hierarchical(&self, name: &PhpValue) -> Result<PhpValue, TaxonomyError> {
        Ok(self
            .property(name, "hierarchical")?
            .unwrap_or(PhpValue::Bool(false)))
    }

    /// `is_taxonomy_viewable( $taxonomy )` for a scalar: `publicly_queryable` as stored, `false` for a name that is
    /// not registered (or not a string). Given an object, WordPress reads that object's property: the caller's.
    pub fn is_viewable(&self, name: &PhpValue) -> Result<PhpValue, TaxonomyError> {
        Ok(self
            .property(name, "publicly_queryable")?
            .unwrap_or(PhpValue::Bool(false)))
    }
}

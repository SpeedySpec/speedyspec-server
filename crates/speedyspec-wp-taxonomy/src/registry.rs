//! The Rust taxonomy registry (Registry): the source of a native path with no PHP. During a PHP request PHP's
//! `$wp_taxonomies` is authoritative instead, read through its own adapter.

use indexmap::IndexMap;
use speedyspec_php_serialize::semantics::{to_array_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::PostTypes;
use speedyspec_wp_taxonomy_contracts::{
    FieldRow, Formatting, Notices, Taxonomies, TaxonomyError, TaxonomyName, TaxonomyObject,
    TaxonomyState, TermError, Translator,
};

use crate::labels::truthy;
use crate::{
    InitialContext, NAME_LENGTH_VERSION, ResolveContext, add_object_type, check_name,
    default_labels, initial_calls, merge_filtered_labels, remove_object_type, resolve_taxonomy,
    taxonomy_labels,
};

/// The ports registering calls out through.
#[derive(Clone, Copy)]
pub struct RegistryPorts<'a> {
    /// The labels' and messages' translations.
    pub translator: &'a dyn Translator,
    /// `wp_parse_args()` and `sanitize_title_with_dashes()`.
    pub formatting: &'a dyn Formatting,
    /// `_doing_it_wrong()`.
    pub notices: &'a dyn Notices,
}

/// Registered taxonomies by name, in registration order.
///
/// Registering here runs the rules with no hook callbacks, no rewrite calls and no default term: on a native
/// path, whether a hook has a PHP callback decides whether Rust may answer at all (the read API's check, a later
/// phase), and the rewrite rules and terms belong to their own seams.
#[derive(Debug, Clone, Default)]
pub struct TaxonomyRegistry {
    taxonomies: IndexMap<TaxonomyName, TaxonomyState>,
}

impl TaxonomyRegistry {
    /// A registry holding `create_initial_taxonomies()`' eight taxonomies.
    pub fn with_initial(
        ctx: &InitialContext,
        resolve: &ResolveContext,
        ports: &RegistryPorts,
    ) -> Self {
        let mut registry = Self::default();
        for call in initial_calls(ctx, ports.translator) {
            // The built-in names and args always register.
            let _ = registry.register(
                &PhpValue::Str(call.name.as_bytes().to_vec()),
                &call.object_type,
                call.args,
                resolve,
                ports,
            );
        }
        registry
    }

    /// Stores a taxonomy's object as it is, under `name` (in place when the name is registered): a source seeded
    /// from elsewhere, such as a recorded registry.
    pub fn insert(&mut self, name: TaxonomyName, state: TaxonomyState) {
        self.taxonomies.insert(name, state);
    }

    /// A registered taxonomy's object, to change it as a plugin changes `$wp_taxonomies[ $name ]`.
    pub fn state_mut(&mut self, name: &[u8]) -> Option<&mut TaxonomyState> {
        self.taxonomies.get_mut(&TaxonomyName::new(name))
    }

    /// `register_taxonomy( $name, $object_type, $args )` with `$args` parsed: the name check (its notice and
    /// `WP_Error`), `set_props()` with the labels, and the object stored under the key PHP stores it under (in
    /// place when the name is registered). Answers that key.
    pub fn register(
        &mut self,
        name: &PhpValue,
        object_type: &PhpValue,
        args: Vec<(PhpKey, PhpValue)>,
        resolve: &ResolveContext,
        ports: &RegistryPorts,
    ) -> Result<Result<TaxonomyName, TermError>, TaxonomyError> {
        if let Some(error) = check_name(name)? {
            let message = ports.translator.translate(error.message(), None);
            ports
                .notices
                .doing_it_wrong("register_taxonomy", &message, NAME_LENGTH_VERSION);
            return Ok(Err(error));
        }
        let mut state = resolve_taxonomy(name, object_type, args, resolve, ports.formatting)?;
        let steps = taxonomy_labels(
            &mut state,
            &default_labels(ports.translator),
            ports.translator,
        );
        state.labels = merge_filtered_labels(&steps.defaults, &steps.defaults);
        state.label = match &state.labels {
            PhpValue::Object { properties, .. } => properties
                .iter()
                .find(|(k, _)| *k == PhpKey::Str(b"name".to_vec()))
                .map(|(_, v)| v.clone())
                .unwrap_or(PhpValue::Null),
            _ => PhpValue::Null,
        };
        let key = to_array_key(name)
            .map(|k| TaxonomyName::from_key(&k))
            .unwrap_or_else(|| TaxonomyName::new(to_php_string(name)));
        self.taxonomies.insert(key.clone(), state);
        Ok(Ok(key))
    }

    /// `unregister_taxonomy( $name )`: `invalid_taxonomy` for an unregistered or a built-in taxonomy.
    pub fn unregister(&mut self, name: &[u8]) -> Result<(), TermError> {
        let key = TaxonomyName::new(name);
        match self.taxonomies.get(&key) {
            None => Err(TermError::InvalidTaxonomy),
            Some(state) if truthy(&state.builtin) => Err(TermError::BuiltinTaxonomy),
            Some(_) => {
                self.taxonomies.shift_remove(&key);
                Ok(())
            }
        }
    }

    /// `register_taxonomy_for_object_type( $taxonomy, $object_type )`: `false` for an unregistered taxonomy or post
    /// type.
    pub fn register_for_object_type(
        &mut self,
        taxonomy: &[u8],
        object_type: &PhpValue,
        post_types: &dyn PostTypes,
    ) -> bool {
        if !self.known_type(taxonomy, object_type, post_types) {
            return false;
        }
        let state = self
            .taxonomies
            .get_mut(&TaxonomyName::new(taxonomy))
            .expect("checked");
        state.object_type = add_object_type(&state.object_type, object_type);
        true
    }

    /// `unregister_taxonomy_for_object_type( $taxonomy, $object_type )`: `false` for an unregistered taxonomy or
    /// post type, or a type the taxonomy does not have.
    pub fn unregister_for_object_type(
        &mut self,
        taxonomy: &[u8],
        object_type: &PhpValue,
        post_types: &dyn PostTypes,
    ) -> bool {
        if !self.known_type(taxonomy, object_type, post_types) {
            return false;
        }
        let state = self
            .taxonomies
            .get_mut(&TaxonomyName::new(taxonomy))
            .expect("checked");
        match remove_object_type(&state.object_type, object_type) {
            Some(types) => {
                state.object_type = types;
                true
            }
            None => false,
        }
    }

    fn known_type(
        &self,
        taxonomy: &[u8],
        object_type: &PhpValue,
        post_types: &dyn PostTypes,
    ) -> bool {
        self.taxonomies.contains_key(&TaxonomyName::new(taxonomy))
            && std::str::from_utf8(&to_php_string(object_type))
                .ok()
                .is_some_and(|name| post_types.post_type(name).is_some())
    }
}

impl Taxonomies for TaxonomyRegistry {
    fn taxonomy(&self, name: &[u8]) -> Result<Option<TaxonomyObject>, TaxonomyError> {
        let key = TaxonomyName::new(name);
        Ok(self.taxonomies.get(&key).map(|state| TaxonomyObject {
            name: key.clone(),
            state: state.clone(),
        }))
    }

    fn taxonomies(&self) -> Result<Vec<TaxonomyObject>, TaxonomyError> {
        Ok(self
            .taxonomies
            .iter()
            .map(|(name, state)| TaxonomyObject {
                name: name.clone(),
                state: state.clone(),
            })
            .collect())
    }

    fn exists(&self, name: &[u8]) -> Result<bool, TaxonomyError> {
        Ok(self.taxonomies.contains_key(&TaxonomyName::new(name)))
    }

    fn field(&self, name: &[u8], field: &str) -> Result<Option<PhpValue>, TaxonomyError> {
        Ok(self
            .taxonomies
            .get(&TaxonomyName::new(name))
            .and_then(|state| state.get(field.as_bytes()))
            .filter(|v| **v != PhpValue::Null)
            .cloned())
    }

    fn fields(&self, fields: &[&str]) -> Result<Vec<FieldRow>, TaxonomyError> {
        Ok(self
            .taxonomies
            .iter()
            .map(|(name, state)| {
                let values = fields
                    .iter()
                    .map(|f| {
                        state
                            .get(f.as_bytes())
                            .filter(|v| **v != PhpValue::Null)
                            .cloned()
                    })
                    .collect();
                (name.clone(), values)
            })
            .collect())
    }
}

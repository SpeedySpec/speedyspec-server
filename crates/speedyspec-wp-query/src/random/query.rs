//! `wp_is_random_content_query()` (L1308), `wp_get_random_content_post_types()` (L1341) and
//! `wp_random_content_pre_get_posts()` (L1413).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::RandomContentApi;
use crate::parse::{QueryThis, across};
use crate::php::array::array_intersect;
use crate::php::{identical, key, list, string, to_array, truthy, type_error};

/// The query vars `wp_random_content_pre_get_posts()` sets after the post types and the sample, in RC2's order.
const FIXED_VARS: [(&str, Fixed); 8] = [
    ("post_status", Fixed::Text("publish")),
    ("has_password", Fixed::Flag(false)),
    ("random_sample_ids", Fixed::Sample),
    ("ignore_sticky_posts", Fixed::Flag(true)),
    ("no_found_rows", Fixed::Flag(true)),
    ("update_post_meta_cache", Fixed::Flag(false)),
    ("update_post_term_cache", Fixed::Flag(false)),
    ("suppress_filters", Fixed::Flag(false)),
];

/// A value `wp_random_content_pre_get_posts()` sets.
#[derive(Clone, Copy)]
enum Fixed {
    Text(&'static str),
    Flag(bool),
    /// `wp_get_random_content_sample_ids()`.
    Sample,
}

impl RandomContentApi {
    /// `wp_is_random_content_query( $query )` (L1308): `$query->is_random()`, `$query->is_main_query()`, not
    /// `is_admin()`, the redirect enabled, a `GET` or `HEAD` request (`$_SERVER['REQUEST_METHOD']` upper-cased), and a
    /// randomable post type, each only where the one before it holds.
    pub fn is_random_content_query(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        let request = &*self.runner.parser().ports().request;
        if !this.is_random(state)?
            || !this.is_main_query(state)?
            || across(this, state, || request.is_admin())?
            || !self.enabled(&mut Some((this, &mut *state)))?
        {
            return Ok(false);
        }
        let method = request
            .request_method()
            .map(|m| m.to_ascii_uppercase())
            .unwrap_or_default();
        if method != b"GET" && method != b"HEAD" {
            return Ok(false);
        }
        Ok(!self.post_types(this, state)?.is_empty())
    }

    /// `wp_get_random_content_post_types( $query )` (L1341): the `post_type` var, or for an empty one the searchable
    /// post types using a queried taxonomy (on a taxonomy archive whose `tax_query` is a `WP_Tax_Query`), else `post`
    /// (unless it searches), else every searchable type; then each string among them whose registered type is
    /// `randomable`, as its `name`.
    pub fn post_types(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Vec<PhpValue>, QueryError> {
        let ports = self.runner.parser().ports();
        let objects = &*ports.objects;
        let mut post_types = this.get(state, &string("post_type"), None)?;
        let tax_query = state.tax_query.clone().unwrap_or(PhpValue::Null);
        if !truthy(&post_types)
            && this.is_tax(state, &[])?
            && objects.instance_of(&tax_query, "WP_Tax_Query")
        {
            // Match WP_Query::get_posts(): searchable post types using any of the queried taxonomies.
            post_types = list(self.taxonomy_post_types(&tax_query)?);
        } else if !truthy(&post_types) && !this.is_search(state)? {
            post_types = list(vec![string("post")]);
        }
        if !truthy(&post_types) || identical(&post_types, &string("any")) {
            post_types = PhpValue::Array(self.searchable()?);
        }
        let mut random = Vec::new();
        for (_, post_type) in to_array(objects, post_types)? {
            // Plugins may set invalid values on the `post_type` query variable.
            if !matches!(post_type, PhpValue::Str(_)) {
                continue;
            }
            let posts = &*ports.posts;
            let object = across(this, state, || posts.post_type_object(&post_type))?;
            if truthy(&object) && truthy(&self.runner.parser().property_of(&object, b"randomable")?)
            {
                random.push(self.runner.parser().property_of(&object, b"name")?);
            }
        }
        Ok(random)
    }

    /// `wp_random_content_pre_get_posts( $query )` (L1413): on a random-content query, `post_type` set to the
    /// randomable types, then `post_status`, `has_password`, `random_sample_ids` (a new sample),
    /// `ignore_sticky_posts`, `no_found_rows`, the two cache flags and `suppress_filters`, each through `$query->set()`.
    pub fn pre_get_posts(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        if !self.is_random_content_query(this, state)? {
            return Ok(());
        }
        let post_types = list(self.post_types(this, state)?);
        this.set(state, &string("post_type"), post_types)?;
        for (name, fixed) in FIXED_VARS {
            let value = match fixed {
                Fixed::Text(text) => string(text),
                Fixed::Flag(flag) => PhpValue::Bool(flag),
                Fixed::Sample => list(
                    self.sample_ids_over(&mut Some((this, &mut *state)))?
                        .into_iter()
                        .map(PhpValue::Int)
                        .collect(),
                ),
            };
            this.set(state, &string(name), value)?;
        }
        Ok(())
    }

    /// L1347-L1358: the searchable post types (`get_post_types( array( 'exclude_from_search' => false ) )`) whose
    /// taxonomies (`get_taxonomies_for_attachments()` for `attachment`, else `get_object_taxonomies()`) intersect
    /// `array_keys( $query->tax_query->queried_terms )`.
    fn taxonomy_post_types(&self, tax_query: &PhpValue) -> Result<Vec<PhpValue>, QueryError> {
        let ports = self.runner.parser().ports();
        let queried = ports
            .objects
            .property(tax_query, b"queried_terms")?
            .unwrap_or(PhpValue::Null);
        let PhpValue::Array(queried) = &queried else {
            return Err(type_error("array_keys", 1, "array", "array", &queried));
        };
        let taxonomies: Vec<(PhpKey, PhpValue)> = queried
            .iter()
            .enumerate()
            .map(|(i, (k, _))| {
                let name = match k {
                    PhpKey::Int(n) => PhpValue::Int(*n),
                    PhpKey::Str(s) => PhpValue::Str(s.clone()),
                };
                (PhpKey::Int(i as i64), name)
            })
            .collect();
        let mut found = Vec::new();
        for (_, post_type) in self.searchable()? {
            let object_taxonomies = if identical(&post_type, &string("attachment")) {
                ports.terms.taxonomies_for_attachments()?
            } else {
                ports.terms.object_taxonomies(&post_type)?
            };
            let PhpValue::Array(object_taxonomies) = &object_taxonomies else {
                return Err(type_error(
                    "array_intersect",
                    2,
                    "array",
                    "array",
                    &object_taxonomies,
                ));
            };
            if !array_intersect(&*ports.strings, &taxonomies, object_taxonomies)?.is_empty() {
                found.push(post_type);
            }
        }
        Ok(found)
    }

    /// `get_post_types( array( 'exclude_from_search' => false ) )`: the names, keyed as the registry keys them.
    fn searchable(&self) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        self.runner
            .get_post_types(&[(key("exclude_from_search"), PhpValue::Bool(false))])
    }
}

//! `get_posts()`'s `fields` branches (class-wp-query.php L3292-L3398), Composed Method steps in RC2's order: what a
//! query cache hit gives for `ids`
//! (the cached ints), `id=>parent` (the parents from the `posts` group's `post_parent:N` keys, as `stdClass` rows
//! and the `ID => parent` map) and every other `fields` (the posts primed and built); then the `ids` and `id=>parent`
//! modes of a query that missed: the column or the rows (unless `posts_pre_query` answered), the count,
//! `set_found_posts()`, the `id=>parent` rows' `ID` and `post_parent` cast to int in place (through
//! [`ObjectValues::set_property`](speedyspec_wp_query_contracts::ObjectValues::set_property)) with the `post_parent:N`
//! keys added, and the cache write. A live `Countable` and `ArrayAccess` list of rows (a filter's `ArrayObject`) is
//! counted by its `count()`, walked by `foreach` and each row reached by its `offsetGet()`, as PHP does.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::execute::Execution;
use crate::parse::vars::read;
use crate::parse::{QueryThis, across};
use crate::php::cast::int_cast;
use crate::php::{count, count_value, foreach_pairs, list, string, type_error};

/// `new stdClass()` with `ID` and `post_parent` set, in that order.
fn id_parent_row(id: i64, parent: i64) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (PhpKey::Str(b"ID".to_vec()), PhpValue::Int(id)),
            (PhpKey::Str(b"post_parent".to_vec()), PhpValue::Int(parent)),
        ],
    }
}

/// `array_map( 'intval', $values )` of one array (keys kept); anything but an array is `array_map()`'s `TypeError`.
fn intvals(values: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    let PhpValue::Array(items) = values else {
        return Err(type_error("array_map", 2, "array", "array", values));
    };
    Ok(items
        .iter()
        .map(|(k, v)| (k.clone(), PhpValue::Int(int_cast(v))))
        .collect())
}

/// `'post_parent:' . (string) $id`.
fn parent_key(id: i64) -> Vec<u8> {
    format!("post_parent:{id}").into_bytes()
}

impl QueryRunnerApi {
    /// L3292-L3343: a query cache hit, through its `fields` branch. `ids` and `id=>parent` return their answer;
    /// every other `fields` leaves the posts built and goes on (`None`).
    pub(super) fn cache_hit(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        cached: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError> {
        let post_ids = intvals(&read(cached, &string("posts"))?)?;
        state.post_count = Some(PhpValue::Int(post_ids.len() as i64));
        state.found_posts = Some(read(cached, &string("found_posts"))?);
        state.max_num_pages = Some(read(cached, &string("max_num_pages"))?);
        let ids: Vec<PhpValue> = post_ids.iter().map(|(_, v)| v.clone()).collect();
        if self.fields_are(state, "ids")? {
            Self::set_posts(this, state, PhpValue::Array(post_ids));
            return Ok(Some(Self::posts_of(state)));
        }
        if self.fields_are(state, "id=>parent")? {
            across(this, state, || {
                self.ports.parser.posts.prime_parent_id_caches(&ids)
            })?;
            let keys: Vec<PhpValue> = ids
                .iter()
                .map(|id| PhpValue::Str(parent_key(int_cast(id))))
                .collect();
            let cached_parents = self.query_cache().get_multiple(&keys, "posts")?;
            let mut post_parents = Vec::new();
            let mut posts = Vec::new();
            for (key, parent) in cached_parents {
                let key = match key {
                    PhpKey::Str(bytes) => bytes,
                    PhpKey::Int(i) => i.to_string().into_bytes(),
                };
                let id = int_cast(&PhpValue::Str(crate::php::strings::str_replace(
                    b"post_parent:",
                    b"",
                    &key,
                )));
                let parent = int_cast(&parent);
                posts.push(id_parent_row(id, parent));
                post_parents.push((PhpKey::Int(id), PhpValue::Int(parent)));
            }
            Self::set_posts(this, state, list(posts));
            return Ok(Some(PhpValue::Array(post_parents)));
        }
        let (terms, meta) = self.cache_flags(state)?;
        across(this, state, || {
            self.ports.parser.posts.prime_post_caches(&ids, terms, meta)
        })?;
        let posts = self.posts_from(this, state, &PhpValue::Array(post_ids))?;
        Self::set_posts(this, state, posts);
        Ok(None)
    }

    /// L3349-L3398: the `ids` and `id=>parent` modes, `None` for any other `fields`.
    pub(super) fn fields_modes(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
        run: &Execution,
    ) -> Result<Option<PhpValue>, QueryError> {
        if self.fields_are(state, "ids")? {
            if matches!(Self::posts_of(state), PhpValue::Null) {
                let request = state.request.clone().unwrap_or(PhpValue::Null);
                let col = self.get_col_of(this, state, &request)?;
                Self::set_posts(this, state, col);
            }
            let ints = PhpValue::Array(intvals(&Self::posts_of(state))?);
            Self::set_posts(this, state, ints);
            state.post_count = Some(PhpValue::Int(count(&Self::posts_of(state))? as i64));
            self.found_posts_now(this, state, build)?;
            if self.cache_results(state)? && run.cacheable {
                self.store(state, run, Self::posts_of(state))?;
            }
            return Ok(Some(Self::posts_of(state)));
        }
        if !self.fields_are(state, "id=>parent")? {
            return Ok(None);
        }
        if matches!(Self::posts_of(state), PhpValue::Null) {
            let request = state.request.clone().unwrap_or(PhpValue::Null);
            let rows = self.get_results_of(this, state, &request)?;
            Self::set_posts(this, state, rows);
        }
        let objects = &*self.ports.parser.objects;
        let posts = Self::posts_of(state);
        state.post_count = Some(PhpValue::Int(count_value(objects, &posts)?));
        self.found_posts_now(this, state, build)?;

        let mut post_parents: Vec<(PhpKey, PhpValue)> = Vec::new();
        let mut post_ids = Vec::new();
        let mut parents_cache: Vec<(PhpKey, PhpValue)> = Vec::new();
        let posts = Self::posts_of(state);
        let entries = match &posts {
            PhpValue::Array(items) => items.clone(),
            PhpValue::Custom { .. } => foreach_pairs(objects, &posts)?,
            // `foreach` over anything else visits nothing (PHP only warns); an object's own `[ $key ]` write would
            // be PHP's `Error`, and its properties are what `foreach` visits.
            PhpValue::Object { class, properties } if !properties.is_empty() => {
                return Err(QueryError::Thrown {
                    class: "Error".into(),
                    message: format!("Cannot use object of type {class} as array"),
                });
            }
            _ => Vec::new(),
        };
        for (key, post) in &entries {
            let id = int_cast(&self.parser.property_of(post, b"ID")?);
            let parent = if let PhpValue::Custom { .. } = posts {
                // `$this->posts[ $key ]->ID = …`: the row is the object's `offsetGet()`, asked again for each write,
                // after the value it is given.
                let offset = match key {
                    PhpKey::Int(i) => PhpValue::Int(*i),
                    PhpKey::Str(s) => PhpValue::Str(s.clone()),
                };
                let mut row = objects.offset_get(&posts, &offset)?;
                objects.set_property(&mut row, b"ID", PhpValue::Int(id))?;
                let parent = int_cast(&self.parser.property_of(post, b"post_parent")?);
                let mut row = objects.offset_get(&posts, &offset)?;
                objects.set_property(&mut row, b"post_parent", PhpValue::Int(parent))?;
                parent
            } else {
                let mut element = post.clone();
                objects.set_property(&mut element, b"ID", PhpValue::Int(id))?;
                let parent = int_cast(&self.parser.property_of(post, b"post_parent")?);
                objects.set_property(&mut element, b"post_parent", PhpValue::Int(parent))?;
                if let Some(PhpValue::Array(items)) = state.posts.as_mut()
                    && let Some(slot) = items.iter_mut().find(|(k, _)| k == key)
                {
                    slot.1 = element;
                }
                parent
            };
            match post_parents.iter_mut().find(|(k, _)| *k == PhpKey::Int(id)) {
                Some(slot) => slot.1 = PhpValue::Int(parent),
                None => post_parents.push((PhpKey::Int(id), PhpValue::Int(parent))),
            }
            post_ids.push(PhpValue::Int(id));
            let cache_key = PhpKey::Str(parent_key(id));
            match parents_cache.iter_mut().find(|(k, _)| *k == cache_key) {
                Some(slot) => slot.1 = PhpValue::Int(parent),
                None => parents_cache.push((cache_key, PhpValue::Int(parent))),
            }
        }
        self.query_cache().add_multiple(parents_cache, "posts")?;
        if self.cache_results(state)? && run.cacheable {
            self.store(state, run, list(post_ids))?;
        }
        Ok(Some(PhpValue::Array(post_parents)))
    }
}

//! `get_queried_object()` and `get_queried_object_id()` (class-wp-query.php L4021-L4122): the term, post type, posts
//! page, post or author the query is for, cached in `queried_object` while `isset()` holds for it.
//!
//! Every lookup goes through a port, as WordPress calls a function: the term functions (`get_term()`,
//! `get_term_by()`, `_make_cat_compat()`), the posts seam (`get_post_type_object()`, `get_post()`), the user
//! functions (`get_user_by()`, `get_userdata()`) and the options (`page_for_posts`). Each `$this->get()` and the
//! read of `$this->tax_query->queried_terms` go through `$this`, so a subclass's `get()` runs where WordPress calls
//! it.

use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookName};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::query::on;
use super::vars::{empty, read};
use super::{QueryParserApi, QueryThis, across};
use crate::hooks::hook_error;
use crate::php::cast::int_cast;
use crate::php::{array_key_first, identical, reset, string, truthy};

/// `get_queried_object()` and `get_queried_object_id()` (L4021, L4119): the vars it asks `$this->get()` for, the tax
/// query's `queried_terms`, the post, and the flags it branches on, with the two properties it writes.
pub const QUERIED_OBJECT_FIELDS: &[&str] = &[
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
];

/// A taxonomy name as the term functions take it: an int key (an all-digit name) as its digits.
fn taxonomy_name(key: &PhpKey) -> Vec<u8> {
    match key {
        PhpKey::Int(i) => i.to_string().into_bytes(),
        PhpKey::Str(s) => s.clone(),
    }
}

impl QueryParserApi {
    /// `$value->$name` as PHP reads it from outside the object: the property where `isset()` holds, else null (PHP
    /// warns of a missing property, and of a read on anything but an object).
    pub(crate) fn property_of(
        &self,
        value: &PhpValue,
        name: &[u8],
    ) -> Result<PhpValue, QueryError> {
        match value {
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => Ok(self
                .ports
                .objects
                .property(value, name)?
                .unwrap_or(PhpValue::Null)),
            _ => Ok(PhpValue::Null),
        }
    }

    /// `is_wp_error( $thing )` (load.php): `$thing instanceof WP_Error`, firing the `is_wp_error_instance` action
    /// with it when it is one (the action skipped, but counted, when nothing is hooked).
    fn is_wp_error(&self, thing: &PhpValue) -> Result<bool, QueryError> {
        if !self.ports.objects.instance_of(thing, "WP_Error") {
            return Ok(false);
        }
        let hooks = &*self.ports.hooks;
        let name = HookName::from("is_wp_error_instance");
        if !hooks
            .skip_if_empty(&name, Count::Actions)
            .map_err(hook_error)?
        {
            hooks
                .do_action(&name, vec![to_hook_value(thing)])
                .map_err(hook_error)?;
        }
        Ok(true)
    }

    /// L4030-L4072: the term a category, tag or taxonomy query is for, `None` where WordPress leaves `$term` unset.
    fn queried_term(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Option<PhpValue>, QueryError> {
        let terms = &*self.ports.terms;
        if on(&state.flags.is_category) {
            let cat = this.get(state, &string("cat"), None)?;
            let category_name = this.get(state, &string("category_name"), None)?;

            if truthy(&cat) {
                return Ok(Some(across(this, state, || {
                    terms.get_term(&cat, b"category")
                })?));
            } else if truthy(&category_name) {
                return Ok(Some(across(this, state, || {
                    terms.get_term_by(&string("slug"), &category_name, b"category")
                })?));
            }
        } else if on(&state.flags.is_tag) {
            let tag_id = this.get(state, &string("tag_id"), None)?;
            let tag = this.get(state, &string("tag"), None)?;

            if truthy(&tag_id) {
                return Ok(Some(across(this, state, || {
                    terms.get_term(&tag_id, b"post_tag")
                })?));
            } else if truthy(&tag) {
                return Ok(Some(across(this, state, || {
                    terms.get_term_by(&string("slug"), &tag, b"post_tag")
                })?));
            }
        } else {
            // For other tax queries, grab the first term from the first clause.
            let queried_terms = this.tax_queried_terms(state)?;
            if !is_empty(&queried_terms) {
                let matched_taxonomy =
                    array_key_first(&queried_terms)?.expect("a non-empty array has a first key");
                let key = match &matched_taxonomy {
                    PhpKey::Int(i) => PhpValue::Int(*i),
                    PhpKey::Str(s) => PhpValue::Str(s.clone()),
                };
                let query = read(&queried_terms, &key)?;
                let taxonomy = taxonomy_name(&matched_taxonomy);

                if !empty(&query, &string("terms"))? {
                    let field = read(&query, &string("field"))?;
                    let first = reset(&*self.ports.objects, &read(&query, &string("terms"))?)?;
                    if identical(&string("term_id"), &field) {
                        return Ok(Some(across(this, state, || {
                            terms.get_term(&first, &taxonomy)
                        })?));
                    }
                    // `$query['field']` as it is: get_term_by() compares it strictly and loosely itself.
                    return Ok(Some(across(this, state, || {
                        terms.get_term_by(&field, &first, &taxonomy)
                    })?));
                }
            }
        }
        Ok(None)
    }

    /// `get_queried_object()` (L4021).
    pub(super) fn get_queried_object_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        // `isset( $this->queried_object )`: an explicit null recomputes.
        if let Some(object) = &state.queried_object
            && !matches!(object, PhpValue::Null)
        {
            return Ok(object.clone());
        }

        state.queried_object = Some(PhpValue::Null);
        state.queried_object_id = Some(PhpValue::Null);

        if on(&state.flags.is_category) || on(&state.flags.is_tag) || on(&state.flags.is_tax) {
            if let Some(term) = self.queried_term(this, state)?
                && truthy(&term)
                && !self.is_wp_error(&term)?
            {
                state.queried_object = Some(term.clone());
                state.queried_object_id = Some(PhpValue::Int(int_cast(
                    &self.property_of(&term, b"term_id")?,
                )));

                if on(&state.flags.is_category)
                    && identical(&string("category"), &self.property_of(&term, b"taxonomy")?)
                {
                    // `_make_cat_compat( $this->queried_object )`, which changes it by reference.
                    let compat = across(this, state, || self.ports.terms.make_cat_compat(&term))?;
                    state.queried_object = Some(compat);
                }
            }
        } else if on(&state.flags.is_post_type_archive) {
            let mut post_type = this.get(state, &string("post_type"), None)?;
            if matches!(post_type, PhpValue::Array(_)) {
                post_type = reset(&*self.ports.objects, &post_type)?;
            }

            state.queried_object = Some(self.ports.posts.post_type_object(&post_type)?);
        } else if on(&state.flags.is_posts_page) {
            let page_for_posts = self.option(this, state, "page_for_posts")?;
            let posts_page = across(this, state, || self.ports.posts.get_post(&page_for_posts))?;
            if truthy(&posts_page) {
                state.queried_object = Some(posts_page.clone());
                state.queried_object_id = Some(PhpValue::Int(int_cast(
                    &self.property_of(&posts_page, b"ID")?,
                )));
            }
        } else if on(&state.flags.is_singular) && state.post.as_ref().is_some_and(truthy) {
            let post = state.post.clone().unwrap_or(PhpValue::Null);
            state.queried_object = Some(post.clone());
            state.queried_object_id =
                Some(PhpValue::Int(int_cast(&self.property_of(&post, b"ID")?)));
        } else if on(&state.flags.is_author) {
            let author = int_cast(&this.get(state, &string("author"), None)?);
            let author_name = this.get(state, &string("author_name"), None)?;

            if author != 0 {
                state.queried_object_id = Some(PhpValue::Int(author));
            } else if truthy(&author_name) {
                let user = across(this, state, || {
                    self.ports.users.get_user_by(b"slug", &author_name)
                })?;
                if truthy(&user) {
                    state.queried_object_id = Some(self.property_of(&user, b"ID")?);
                }
            }

            if let Some(id) = state.queried_object_id.clone()
                && truthy(&id)
            {
                let user = across(this, state, || self.ports.users.get_userdata(&id))?;
                if truthy(&user) {
                    state.queried_object = Some(user);
                }
            }
        }

        Ok(state.queried_object.clone().unwrap_or(PhpValue::Null))
    }

    /// `get_queried_object_id()` (L4119): `$this->get_queried_object()`, then `$this->queried_object_id ?? 0`.
    pub(super) fn get_queried_object_id_body(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        this.get_queried_object(state)?;
        Ok(match &state.queried_object_id {
            Some(id) if !matches!(id, PhpValue::Null) => id.clone(),
            _ => PhpValue::Int(0),
        })
    }
}

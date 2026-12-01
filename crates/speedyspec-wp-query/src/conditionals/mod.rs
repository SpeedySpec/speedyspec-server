//! `WP_Query`'s `is_*()` methods that take arguments or read options (class-wp-query.php L4217-L4810, WordPress
//! 7.2-RC2), as [`QueryLoopApi`]'s `*_with` methods over `$this`.
//!
//! Each body is WordPress's, in RC2's order: the flag, the empty argument, `$this->get_queried_object()` (through
//! `$this`, so a subclass's override runs), then `array_map( 'strval', (array) $x )` and the strict `in_array()` of
//! the object's id (cast to a string), title and name, or term id, name and slug ([`objects`]). `is_page()` and
//! `is_single()` then look each value with a `/` past its first byte up with `get_page_by_path()`; `is_tax()`
//! intersects the registered taxonomies; `is_feed()` reads the `feed` var `'feed'` as `get_default_feed()`; and
//! `is_front_page()` and `is_privacy_policy()` read the options (decision-4 boundaries) and call `$this->is_home()`
//! and `$this->is_page()`.
//!
//! The 18 conditionals that only read a flag keep WordPress's one-line bodies in PHP (decision 2); here they are
//! [`property_conditional`], which `$this`'s `conditional()` answers for query.php's functions.

pub(crate) mod objects;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::cursor::{QueryLoopApi, value};
use crate::parse::{QueryThis, across};
use crate::php::array::array_intersect;
use crate::php::{identical, reset, string, to_array, truthy};
use crate::walk::interpolate;
use objects::{listed, strvals};

/// `is_post_type_archive()` (L4217): the flag and the `post_type` var.
pub const IS_POST_TYPE_ARCHIVE_FIELDS: &[&str] = &["is_post_type_archive", "query_vars"];

/// `is_feed()` (L4486): the flag and the `feed` var.
pub const IS_FEED_FIELDS: &[&str] = &["is_feed", "query_vars"];

/// `is_author()`, `is_category()`, `is_tag()`, `is_tax()` and `is_singular()` (L4282-L4810): the flag (each is among
/// them) and `$this->get_queried_object()`'s.
pub const IS_QUERIED_FIELDS: &[&str] = crate::fields::QUERIED_OBJECT_FIELDS;

/// `is_attachment()` (L4245): the flag and `$this->get_queried_object()`'s.
pub const IS_ATTACHMENT_FIELDS: &[&str] = &[
    "is_attachment",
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

/// `is_page()` (L4606) and `is_privacy_policy()` (L4566, through `$this->is_page()`): the flag and
/// `$this->get_queried_object()`'s.
pub const IS_PAGE_FIELDS: &[&str] = &[
    "is_page",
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

/// `is_single()` (L4740): the flag and `$this->get_queried_object()`'s.
pub const IS_SINGLE_FIELDS: &[&str] = &[
    "is_single",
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

/// `is_front_page()` (L4523): `$this->is_home()` and `$this->is_page()`'s.
pub const IS_FRONT_PAGE_FIELDS: &[&str] = &[
    "is_home",
    "is_page",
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

/// `is_comments_popup()` (L4459): it reads nothing of the query.
pub const IS_COMMENTS_POPUP_FIELDS: &[&str] = &[];

/// The fields the conditional `name` reads (one of the 13 that take arguments or read options, or one of the 18
/// that read a flag, whose list is that flag), or `None` for a name that is neither.
pub fn conditional_fields(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "is_post_type_archive" => IS_POST_TYPE_ARCHIVE_FIELDS,
        "is_attachment" => IS_ATTACHMENT_FIELDS,
        "is_author" | "is_category" | "is_tag" | "is_tax" | "is_singular" => IS_QUERIED_FIELDS,
        "is_feed" => IS_FEED_FIELDS,
        "is_front_page" => IS_FRONT_PAGE_FIELDS,
        "is_privacy_policy" | "is_page" => IS_PAGE_FIELDS,
        "is_single" => IS_SINGLE_FIELDS,
        "is_comments_popup" => IS_COMMENTS_POPUP_FIELDS,
        "is_archive" => &["is_archive"],
        "is_date" => &["is_date"],
        "is_day" => &["is_day"],
        "is_comment_feed" => &["is_comment_feed"],
        "is_home" => &["is_home"],
        "is_month" => &["is_month"],
        "is_paged" => &["is_paged"],
        "is_preview" => &["is_preview"],
        "is_robots" => &["is_robots"],
        "is_favicon" => &["is_favicon"],
        "is_search" => &["is_search"],
        "is_time" => &["is_time"],
        "is_trackback" => &["is_trackback"],
        "is_year" => &["is_year"],
        "is_404" => &["is_404"],
        "is_embed" => &["is_embed"],
        "is_sitemap" => &["is_sitemap"],
        "is_random" => &["is_random"],
        _ => return None,
    })
}

/// `(bool) $this->{$name}` of one of the 18 conditionals that only read a flag (`is_archive()` … `is_embed()`), or
/// `$this->is_sitemap` / `$this->is_random` as their typed `: bool` methods return them (PHP's `Error` where the
/// typed property is unset); `None` for any other name.
pub(crate) fn property_conditional(
    state: &QueryState,
    name: &str,
) -> Option<Result<PhpValue, QueryError>> {
    let f = &state.flags;
    let typed = |flag: Option<bool>, property: &str| {
        flag.map(PhpValue::Bool).ok_or_else(|| QueryError::Thrown {
            class: "Error".into(),
            message: format!(
                "Typed property WP_Query::${property} must not be accessed before initialization"
            ),
        })
    };
    let slot = match name {
        "is_archive" => &f.is_archive,
        "is_date" => &f.is_date,
        "is_day" => &f.is_day,
        "is_comment_feed" => &f.is_comment_feed,
        "is_home" => &f.is_home,
        "is_month" => &f.is_month,
        "is_paged" => &f.is_paged,
        "is_preview" => &f.is_preview,
        "is_robots" => &f.is_robots,
        "is_favicon" => &f.is_favicon,
        "is_search" => &f.is_search,
        "is_time" => &f.is_time,
        "is_trackback" => &f.is_trackback,
        "is_year" => &f.is_year,
        "is_404" => &f.is_404,
        "is_embed" => &f.is_embed,
        "is_sitemap" => return Some(typed(f.is_sitemap, "is_sitemap")),
        "is_random" => return Some(typed(f.is_random, "is_random")),
        _ => return None,
    };
    Some(Ok(PhpValue::Bool(truthy(&value(slot)))))
}

/// A flag's truth, `(bool) $this->is_page` and the like.
fn on(flag: &Option<PhpValue>) -> bool {
    truthy(&value(flag))
}

/// The empty string, each conditional's default argument.
fn blank() -> PhpValue {
    string("")
}

impl QueryLoopApi {
    /// `$this->{$name}( ...$args )` of a conditional, `is_main_query()` included, as `$this`'s `conditional()`
    /// answers it: the method's answer, a missing argument its default (`''`). A name no conditional has answers
    /// `false`, as `__call()` answers a method it does not know.
    ///
    /// Its fields, the properties it reads and writes: [`conditional_fields`].
    pub fn conditional_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        name: &str,
        args: &[PhpValue],
    ) -> Result<PhpValue, QueryError> {
        if let Some(answer) = property_conditional(state, name) {
            return answer;
        }
        let empty = blank();
        let arg = |i: usize| args.get(i).unwrap_or(&empty);
        let answer = match name {
            "is_post_type_archive" => self.is_post_type_archive_with(this, state, arg(0))?,
            "is_attachment" => self.is_attachment_with(this, state, arg(0))?,
            "is_author" => self.is_author_with(this, state, arg(0))?,
            "is_category" => self.is_category_with(this, state, arg(0))?,
            "is_tag" => self.is_tag_with(this, state, arg(0))?,
            "is_tax" => self.is_tax_with(this, state, arg(0), arg(1))?,
            "is_comments_popup" => self.is_comments_popup_with(this, state)?,
            "is_feed" => self.is_feed_with(this, state, arg(0))?,
            "is_front_page" => self.is_front_page_with(this, state)?,
            "is_privacy_policy" => self.is_privacy_policy_with(this, state)?,
            "is_page" => self.is_page_with(this, state, arg(0))?,
            "is_single" => self.is_single_with(this, state, arg(0))?,
            "is_singular" => self.is_singular_with(this, state, arg(0))?,
            "is_main_query" => this.is_main_query(state)?,
            _ => false,
        };
        Ok(PhpValue::Bool(answer))
    }

    /// The three identity checks the object conditionals make, stopping at the first that matches:
    /// `in_array( (string) $object->{first}, $values, true )`, then the second and third properties as they are.
    fn identifies(
        &self,
        object: &PhpValue,
        values: &[(PhpKey, PhpValue)],
        [first, second, third]: [&[u8]; 3],
    ) -> Result<bool, QueryError> {
        let strings = &*self.parser().ports().strings;
        let id = string(interpolate(strings, &self.property(object, first)?)?);
        Ok(listed(&id, values)
            || listed(&self.property(object, second)?, values)
            || listed(&self.property(object, third)?, values))
    }

    /// `array_map( 'strval', (array) $value )`.
    fn strvals_of(&self, value: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        let ports = self.parser().ports();
        strvals(&*ports.strings, &*ports.objects, value)
    }

    /// `(array) $value`.
    fn cast(&self, value: &PhpValue) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
        to_array(&*self.parser().ports().objects, value.clone())
    }

    /// `is_post_type_archive( $post_types )` (L4217): the flag where `post_types` is empty or the flag is off;
    /// otherwise the `post_type` var (its first entry for an array) through `get_post_type_object()`, and its `name`
    /// strictly in `(array) $post_types`.
    ///
    /// Its fields, the properties it reads and writes: [`IS_POST_TYPE_ARCHIVE_FIELDS`].
    pub fn is_post_type_archive_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !truthy(post_types) || !on(&state.flags.is_post_type_archive) {
            return Ok(on(&state.flags.is_post_type_archive));
        }
        let mut post_type = this.get(state, &string("post_type"), None)?;
        if let PhpValue::Array(_) = post_type {
            post_type = reset(&*self.parser().ports().objects, &post_type)?;
        }
        let posts = &*self.parser().ports().posts;
        let object = across(this, state, || posts.post_type_object(&post_type))?;
        if !truthy(&object) {
            return Ok(false);
        }
        Ok(listed(
            &self.property(&object, b"name")?,
            &self.cast(post_types)?,
        ))
    }

    /// `is_attachment( $attachment )` (L4244): the flag; then, for an argument, the queried post's `ID`,
    /// `post_title` or `post_name` (the argument made strings before the object is asked for).
    ///
    /// Its fields, the properties it reads and writes: [`IS_ATTACHMENT_FIELDS`].
    pub fn is_attachment_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        attachment: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !on(&state.flags.is_attachment) {
            return Ok(false);
        }
        if !truthy(attachment) {
            return Ok(true);
        }
        let values = self.strvals_of(attachment)?;
        let post = this.get_queried_object(state)?;
        if !truthy(&post) {
            return Ok(false);
        }
        self.identifies(&post, &values, [b"ID", b"post_title", b"post_name"])
    }

    /// The author, category and tag conditionals' shared body (L4282, L4321, L4360): the flag; then, for an
    /// argument, the queried object and the argument made strings, matched by `fields`.
    fn queried_identifies(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        flag: bool,
        argument: &PhpValue,
        fields: [&[u8]; 3],
    ) -> Result<bool, QueryError> {
        if !flag {
            return Ok(false);
        }
        if !truthy(argument) {
            return Ok(true);
        }
        let object = this.get_queried_object(state)?;
        if !truthy(&object) {
            return Ok(false);
        }
        let values = self.strvals_of(argument)?;
        self.identifies(&object, &values, fields)
    }

    /// `is_author( $author )` (L4282): the queried user's `ID`, `nickname` or `user_nicename`.
    pub fn is_author_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        author: &PhpValue,
    ) -> Result<bool, QueryError> {
        let flag = on(&state.flags.is_author);
        self.queried_identifies(
            this,
            state,
            flag,
            author,
            [b"ID", b"nickname", b"user_nicename"],
        )
    }

    /// `is_category( $category )` (L4321): the queried term's `term_id`, `name` or `slug`.
    pub fn is_category_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        category: &PhpValue,
    ) -> Result<bool, QueryError> {
        let flag = on(&state.flags.is_category);
        self.queried_identifies(this, state, flag, category, [b"term_id", b"name", b"slug"])
    }

    /// `is_tag( $tag )` (L4360): the queried term's `term_id`, `name` or `slug`.
    pub fn is_tag_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        tag: &PhpValue,
    ) -> Result<bool, QueryError> {
        let flag = on(&state.flags.is_tag);
        self.queried_identifies(this, state, flag, tag, [b"term_id", b"name", b"slug"])
    }

    /// `is_tax( $taxonomy, $term )` (L4409): the flag; then, for a taxonomy, the queried object's `taxonomy` strictly
    /// in `array_intersect( array_keys( $wp_taxonomies ), (array) $taxonomy )`; then, for a term, `array_intersect()`
    /// of its `term_id`, `name` and `slug` with `(array) $term`, compared as strings.
    pub fn is_tax_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        taxonomy: &PhpValue,
        term: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !on(&state.flags.is_tax) {
            return Ok(false);
        }
        if !truthy(taxonomy) {
            return Ok(true);
        }
        let queried = this.get_queried_object(state)?;
        let ports = self.parser().ports();
        let terms = &*ports.terms;
        let registered = entries(across(this, state, || terms.taxonomy_names())?);
        let tax_array = array_intersect(&*ports.strings, &registered, &self.cast(taxonomy)?)?;
        let term_array = self.cast(term)?;
        // Check that the taxonomy matches.
        let matches = match self.isset_property(&queried, b"taxonomy")? {
            Some(taxonomy) => !tax_array.is_empty() && listed(&taxonomy, &tax_array),
            None => false,
        };
        if !matches {
            return Ok(false);
        }
        // Only a taxonomy provided.
        if !truthy(term) {
            return Ok(true);
        }
        if self.isset_property(&queried, b"term_id")?.is_none() {
            return Ok(false);
        }
        let identity = entries(vec![
            self.property(&queried, b"term_id")?,
            self.property(&queried, b"name")?,
            self.property(&queried, b"slug")?,
        ]);
        Ok(!array_intersect(&*ports.strings, &identity, &term_array)?.is_empty())
    }

    /// `is_comments_popup()` (L4451): `_deprecated_function( __FUNCTION__, '4.5.0' )` (a boundary: its actions
    /// fire), then `false`.
    ///
    /// Its fields, the properties it reads and writes: [`IS_COMMENTS_POPUP_FIELDS`].
    pub fn is_comments_popup_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        let notices = &*self.runner().ports().notices;
        across(this, state, || {
            notices.query_deprecated_function("is_comments_popup", "4.5.0", b"")
        })?;
        Ok(false)
    }

    /// `is_feed( $feeds )` (L4488): the flag where `feeds` is empty or the flag is off; otherwise the `feed` var
    /// (`'feed'` standing for `get_default_feed()`) strictly in `(array) $feeds`.
    ///
    /// Its fields, the properties it reads and writes: [`IS_FEED_FIELDS`].
    pub fn is_feed_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        feeds: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !truthy(feeds) || !on(&state.flags.is_feed) {
            return Ok(on(&state.flags.is_feed));
        }
        let mut query_var = this.get(state, &string("feed"), None)?;
        if identical(&string("feed"), &query_var) {
            let request = &*self.parser().ports().request;
            query_var = across(this, state, || request.default_feed())?;
        }
        Ok(listed(&query_var, &self.cast(feeds)?))
    }

    /// `is_front_page()` (L4528): `show_on_front` `'posts'` and `$this->is_home()`; or `show_on_front` `'page'`, a
    /// truthy `page_on_front` and `$this->is_page( page_on_front )`, each option read again where RC2 reads it.
    ///
    /// Its fields, the properties it reads and writes: [`IS_FRONT_PAGE_FIELDS`].
    pub fn is_front_page_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        let parser = self.parser();
        // Most likely case.
        if identical(
            &string("posts"),
            &parser.option(this, state, "show_on_front")?,
        ) && this.is_home(state)?
        {
            return Ok(true);
        }
        Ok(identical(
            &string("page"),
            &parser.option(this, state, "show_on_front")?,
        ) && truthy(&parser.option(this, state, "page_on_front")?)
            && {
                let page = parser.option(this, state, "page_on_front")?;
                this.is_page(state, Some(&page))?
            })
    }

    /// `is_privacy_policy()` (L4574): a truthy `wp_page_for_privacy_policy` and `$this->is_page()` of it.
    ///
    /// Its fields, the properties it reads and writes: [`IS_PAGE_FIELDS`].
    pub fn is_privacy_policy_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        let parser = self.parser();
        Ok(
            truthy(&parser.option(this, state, "wp_page_for_privacy_policy")?) && {
                let page = parser.option(this, state, "wp_page_for_privacy_policy")?;
                this.is_page(state, Some(&page))?
            },
        )
    }

    /// The path lookups of `is_page()` and `is_single()` (L4633-L4643, L4769-L4779): each value with a `/` past its
    /// first byte (`strpos()` is falsy at 0) through `get_page_by_path( $path, OBJECT, $post_type )`, matched
    /// strictly by `ID`. `post_type` is `page` for `is_page()`; `None` for `is_single()`, which reads the object's
    /// `post_type` for each lookup.
    fn path_identifies(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        object: &PhpValue,
        values: &[(PhpKey, PhpValue)],
        post_type: Option<&[u8]>,
    ) -> Result<bool, QueryError> {
        let posts = &*self.parser().ports().posts;
        let strings = &*self.parser().ports().strings;
        for (_, path) in values {
            let PhpValue::Str(bytes) = path else {
                continue;
            };
            if !bytes
                .iter()
                .position(|b| *b == b'/')
                .is_some_and(|at| at > 0)
            {
                continue;
            }
            let post_type = match post_type {
                Some(post_type) => post_type.to_vec(),
                None => interpolate(strings, &self.property(object, b"post_type")?)?,
            };
            let found = across(this, state, || posts.page_by_path(path, &post_type))?;
            if truthy(&found)
                && identical(
                    &self.property(&found, b"ID")?,
                    &self.property(object, b"ID")?,
                )
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// `is_page( $page )` (L4610): the flag; then, for an argument, the queried post's `ID`, `post_title` or
    /// `post_name`, then the path lookups as `page`.
    ///
    /// Its fields, the properties it reads and writes: [`IS_PAGE_FIELDS`].
    pub fn is_page_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        page: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !on(&state.flags.is_page) {
            return Ok(false);
        }
        if !truthy(page) {
            return Ok(true);
        }
        let object = this.get_queried_object(state)?;
        if !truthy(&object) {
            return Ok(false);
        }
        let values = self.strvals_of(page)?;
        if self.identifies(&object, &values, [b"ID", b"post_title", b"post_name"])? {
            return Ok(true);
        }
        self.path_identifies(this, state, &object, &values, Some(b"page"))
    }

    /// `is_single( $post )` (L4745): as `is_page()`, the path lookups as the queried post's `post_type`.
    ///
    /// Its fields, the properties it reads and writes: [`IS_SINGLE_FIELDS`].
    pub fn is_single_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !on(&state.flags.is_single) {
            return Ok(false);
        }
        if !truthy(post) {
            return Ok(true);
        }
        let object = this.get_queried_object(state)?;
        if !truthy(&object) {
            return Ok(false);
        }
        let values = self.strvals_of(post)?;
        if self.identifies(&object, &values, [b"ID", b"post_title", b"post_name"])? {
            return Ok(true);
        }
        self.path_identifies(this, state, &object, &values, None)
    }

    /// `is_singular( $post_types )` (L4800): the flag where `post_types` is empty or the flag is off; otherwise the
    /// queried post's `post_type` strictly in `(array) $post_types`.
    ///
    /// Its fields, the properties it reads and writes: [`IS_QUERIED_FIELDS`].
    pub fn is_singular_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post_types: &PhpValue,
    ) -> Result<bool, QueryError> {
        if !truthy(post_types) || !on(&state.flags.is_singular) {
            return Ok(on(&state.flags.is_singular));
        }
        let object = this.get_queried_object(state)?;
        if !truthy(&object) {
            return Ok(false);
        }
        Ok(listed(
            &self.property(&object, b"post_type")?,
            &self.cast(post_types)?,
        ))
    }
}

/// A PHP list's entries, keyed from 0.
fn entries(values: Vec<PhpValue>) -> Vec<(PhpKey, PhpValue)> {
    values
        .into_iter()
        .enumerate()
        .map(|(i, v)| (PhpKey::Int(i as i64), v))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::neutral::PlainStrings;
    use objects::strval;
    use speedyspec_wp_query_contracts::ObjectStrings;

    struct NoStrings;

    impl ObjectStrings for NoStrings {
        fn to_string(&self, _object: &PhpValue) -> Result<Option<Vec<u8>>, QueryError> {
            Ok(None)
        }
    }

    #[test]
    fn strval_reads_scalars_as_php_does() {
        let _ = PlainStrings;
        for (value, expected) in [
            (PhpValue::Int(5), "5"),
            (PhpValue::Float(5.0), "5"),
            (PhpValue::Bool(true), "1"),
            (PhpValue::Bool(false), ""),
            (PhpValue::Null, ""),
            (PhpValue::Array(vec![]), "Array"),
        ] {
            assert_eq!(
                strval(&NoStrings, &value).unwrap(),
                string(expected),
                "{value:?}"
            );
        }
    }

    #[test]
    fn property_conditionals_cast_and_type() {
        let mut state = QueryState::default();
        state.flags.is_home = Some(string("yes"));
        assert_eq!(
            property_conditional(&state, "is_home").unwrap().unwrap(),
            PhpValue::Bool(true)
        );
        state.flags.is_random = None;
        assert!(matches!(
            property_conditional(&state, "is_random").unwrap(),
            Err(QueryError::Thrown { .. })
        ));
        assert!(property_conditional(&state, "is_page").is_none());
    }
}

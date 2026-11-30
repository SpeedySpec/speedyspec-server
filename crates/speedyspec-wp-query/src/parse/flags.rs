//! `parse_query()`'s singular or archive flags (class-wp-query.php L907-L1036): an attachment, a post or a page;
//! else the archive flags (search, time, day, month, year, `m`, week), `parse_tax_query()` through `$this` and the
//! term flags its clauses set, the author, the post type archive, and `is_archive`.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::query::{no, on, yes};
use super::vars::{isset, read};
use super::{QueryParserApi, QueryThis, VarsRef, hooked_call};
use crate::php::cast::{int_cast, wp_checkdate};
use crate::php::sort::spaceship;
use crate::php::{identical, loosely_equal, string, truthy};

impl QueryParserApi {
    /// L907-L1036.
    // WordPress's `name` and `p` branches set the same flag; they stay apart to read as WordPress does.
    #[allow(clippy::if_same_then_else)]
    pub(super) fn singular_or_archive(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let blank = string("");
        if !identical(&self.qv(state, "attachment")?, &blank)
            || !self.qv_empty(state, "attachment_id")?
        {
            state.flags.is_single = yes();
            state.flags.is_attachment = yes();
        } else if !identical(&self.qv(state, "name")?, &blank) {
            state.flags.is_single = yes();
        } else if truthy(&self.qv(state, "p")?) {
            state.flags.is_single = yes();
        } else if !identical(&self.qv(state, "pagename")?, &blank)
            || !self.qv_empty(state, "page_id")?
        {
            state.flags.is_page = yes();
            state.flags.is_single = no();
        } else {
            // Look for archive queries. Dates, categories, authors, search, post type archives.
            self.archive_flags(this, state)?;
        }
        Ok(())
    }

    /// `isset( $this->query['s'] )` on whatever `query` holds (an object is PHP's `Error`).
    fn query_has_search(&self, state: &QueryState) -> Result<bool, QueryError> {
        match &state.query {
            Some(query) => isset(query, &string("s")),
            None => Ok(false),
        }
    }

    /// The date flags (L924-L990).
    fn date_flags(&self, this: &dyn QueryThis, state: &mut QueryState) -> Result<(), QueryError> {
        let blank = string("");
        for name in ["second", "minute", "hour"] {
            if !identical(&self.qv(state, name)?, &blank) {
                state.flags.is_time = yes();
                state.flags.is_date = yes();
            }
        }

        let day = self.qv(state, "day")?;
        if truthy(&day) && !on(&state.flags.is_date) {
            let (year, monthnum) = (self.qv(state, "year")?, self.qv(state, "monthnum")?);
            let date = format!(
                "{:04}-{:02}-{:02}",
                int_cast(&year),
                int_cast(&monthnum),
                int_cast(&day)
            );
            if truthy(&monthnum)
                && truthy(&year)
                && !hooked_call(this, state, &*self.ports.hooks, &["wp_checkdate"], || {
                    wp_checkdate(&*self.ports.hooks, &monthnum, &day, &year, date.as_bytes())
                })?
            {
                self.set_qv(state, "error", string("404"))?;
            } else {
                state.flags.is_day = yes();
                state.flags.is_date = yes();
            }
        }

        let monthnum = self.qv(state, "monthnum")?;
        if truthy(&monthnum) && !on(&state.flags.is_date) {
            if spaceship(&*self.ports.strings, &PhpValue::Int(12), &monthnum)?.is_lt() {
                self.set_qv(state, "error", string("404"))?;
            } else {
                state.flags.is_month = yes();
                state.flags.is_date = yes();
            }
        }

        if truthy(&self.qv(state, "year")?) && !on(&state.flags.is_date) {
            state.flags.is_year = yes();
            state.flags.is_date = yes();
        }

        let m = self.qv(state, "m")?;
        if truthy(&m) {
            state.flags.is_date = yes();
            let len = to_php_string(&m).len();
            if len > 9 {
                state.flags.is_time = yes();
            } else if len > 7 {
                state.flags.is_day = yes();
            } else if len > 5 {
                state.flags.is_month = yes();
            } else {
                state.flags.is_year = yes();
            }
        }

        if truthy(&self.qv(state, "w")?) {
            state.flags.is_date = yes();
        }
        Ok(())
    }

    /// The archive branch (L919-L1035).
    fn archive_flags(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        if self.query_has_search(state)? {
            state.flags.is_search = yes();
        }
        self.date_flags(this, state)?;

        state.query_vars_hash = no();
        this.parse_tax_query(state, VarsRef::Property)?;
        self.term_flags(this, state)?;

        let author = self.qv(state, "author")?;
        state.flags.is_author =
            if is_empty(&author) || loosely_equal(&*self.ports.strings, &string("0"), &author)? {
                no()
            } else {
                yes()
            };
        if !identical(&self.qv(state, "author_name")?, &string("")) {
            state.flags.is_author = yes();
        }

        let post_type = self.qv(state, "post_type")?;
        if !is_empty(&post_type) && !matches!(post_type, PhpValue::Array(_)) {
            let object = self.ports.posts.post_type_object(&post_type)?;
            let has_archive = self.object_property(&Some(object), b"has_archive")?;
            if !is_empty(&has_archive) {
                state.flags.is_post_type_archive = yes();
            }
        }

        let f = &state.flags;
        if on(&f.is_post_type_archive)
            || on(&f.is_date)
            || on(&f.is_author)
            || on(&f.is_category)
            || on(&f.is_tag)
            || on(&f.is_tax)
        {
            state.flags.is_archive = yes();
        }
        Ok(())
    }

    /// L989-L1007: each array clause of `$this->tax_query->queries` with an `operator` other than `NOT IN` sets
    /// `is_category`, `is_tag` or `is_tax` by its taxonomy (`switch` compares loosely).
    fn term_flags(&self, this: &dyn QueryThis, state: &mut QueryState) -> Result<(), QueryError> {
        let queries = this.tax_queries(state)?;
        let PhpValue::Array(queries) = queries else {
            return Ok(());
        };
        for (_, tax_query) in &queries {
            if !matches!(tax_query, PhpValue::Array(_)) {
                continue;
            }
            if isset(tax_query, &string("operator"))?
                && !identical(&read(tax_query, &string("operator"))?, &string("NOT IN"))
            {
                let taxonomy = read(tax_query, &string("taxonomy"))?;
                let strings = &*self.ports.strings;
                if loosely_equal(strings, &taxonomy, &string("category"))? {
                    state.flags.is_category = yes();
                } else if loosely_equal(strings, &taxonomy, &string("post_tag"))? {
                    state.flags.is_tag = yes();
                } else {
                    state.flags.is_tax = yes();
                }
            }
        }
        Ok(())
    }
}

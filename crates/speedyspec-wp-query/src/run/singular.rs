//! `get_posts()`'s singular vars (class-wp-query.php L2190-L2294): `name`, `pagename` (the page by its path, unless
//! it is the posts page), `attachment`, `post_name__in`, `attachment_id`, `p`, `post__in`, `post__not_in`,
//! `post_parent`, `post_parent__in`, `post_parent__not_in` and `page_id`.
//!
//! Each slug goes through `sanitize_title_for_query()` ([`Formatting`](speedyspec_wp_query_contracts::Formatting)),
//! whose answer is put between quotes as WordPress puts it; the id lists are `absint()`ed, made unique and sorted as
//! PHP does it.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::on;
use crate::parse::{QueryThis, across};
use crate::php::ids::absint_map;
use crate::php::sort::{array_unique, php_sort};
use crate::php::{
    identical, implode, is_numeric, loosely_equal, string, to_array, truthy, type_error,
};

/// `is_object( $value )`.
fn is_object(value: &PhpValue) -> bool {
    matches!(
        value,
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
    )
}

impl QueryRunnerApi {
    /// `'' !== $query_vars[ $name ]`.
    fn qv_given(&self, state: &mut QueryState, name: &str) -> Result<bool, QueryError> {
        Ok(!identical(&self.qv(state, name)?, &string("")))
    }

    /// `sanitize_title_for_query( $title )`.
    fn sanitize_title(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        title: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        across(this, state, || {
            self.ports.parser.formatting.sanitize_title_for_query(title)
        })
    }

    /// `sanitize_title_for_query( wp_basename( $path ) )`.
    fn sanitize_basename(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        path: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let base = self.ports.parser.formatting.basename(path)?;
        self.sanitize_title(this, state, &base)
    }

    /// ` AND {$wpdb->posts}.post_name = '<slug>'`.
    fn post_name_where(&self, slug: &PhpValue) -> Result<Vec<u8>, QueryError> {
        Ok([
            b" AND ".as_slice(),
            &self.posts_table(),
            b".post_name = '",
            &self.text(slug)?,
            b"'",
        ]
        .concat())
    }

    /// L2190-L2294, in order.
    pub(super) fn singular(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if self.qv_given(state, "name")? {
            let name = self.qv(state, "name")?;
            let name = self.sanitize_title(this, state, &name)?;
            self.set_qv(state, "name", name)?;
            let name = self.qv(state, "name")?;
            build.where_.extend(self.post_name_where(&name)?);
        } else if self.qv_given(state, "pagename")? {
            self.pagename(this, state, build)?;
        } else if self.qv_given(state, "attachment")? {
            let attachment = self.qv(state, "attachment")?;
            let attachment = self.sanitize_basename(this, state, &attachment)?;
            self.set_qv(state, "attachment", attachment)?;
            let attachment = self.qv(state, "attachment")?;
            self.set_qv(state, "name", attachment.clone())?;
            build.where_.extend(self.post_name_where(&attachment)?);
        } else if let PhpValue::Array(names) = self.qv(state, "post_name__in")?
            && !names.is_empty()
        {
            self.post_name_in(this, state, build, names)?;
        }
        if truthy(&self.qv(state, "attachment_id")?) {
            let id = crate::php::cast::absint(&self.qv(state, "attachment_id")?);
            self.set_qv(state, "p", PhpValue::Int(id))?;
        }
        self.post_ids(state, build)?;
        self.post_parents(state, build)?;
        if truthy(&self.qv(state, "page_id")?) {
            let shows_page = identical(
                &self.option_this(this, state, "show_on_front")?,
                &string("page"),
            );
            if !shows_page
                || !loosely_equal(
                    self.strings(),
                    &self.option_this(this, state, "page_for_posts")?,
                    &self.qv(state, "page_id")?,
                )?
            {
                let page_id = self.qv(state, "page_id")?;
                self.set_qv(state, "p", page_id.clone())?;
                let sql = [b" AND ".as_slice(), &self.posts_table(), b".ID = %d"].concat();
                // `$where =`, not `.=`: the page replaces every condition before it.
                build.where_ = self.prepare_wrapped(&sql, page_id);
            }
        }
        Ok(())
    }

    /// L2198-L2238: the page `pagename` names (the queried object's ID when set, else `get_page_by_path()` in the
    /// first hierarchical queried type that has it), unless it is the posts page; an attachment found so makes the
    /// query an attachment's.
    fn pagename(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let posts = &*self.ports.parser.posts;
        let reqpage = match state.queried_object_id.clone() {
            Some(id) if !matches!(id, PhpValue::Null) => id,
            _ => {
                let post_type = self.qv(state, "post_type")?;
                let mut found: Option<PhpValue> = None;
                if !identical(&post_type, &string("page")) {
                    for (_, name) in to_array(&*self.ports.parser.objects, post_type)? {
                        let object = posts.post_type_object(&name)?;
                        if !truthy(&object)
                            || !truthy(&self.parser.property_of(&object, b"hierarchical")?)
                        {
                            continue;
                        }
                        let pagename = self.qv(state, "pagename")?;
                        let post_type = self.text(&name)?;
                        let page =
                            across(this, state, || posts.page_by_path(&pagename, &post_type))?;
                        let stop = truthy(&page);
                        found = Some(page);
                        if stop {
                            break;
                        }
                    }
                } else {
                    let pagename = self.qv(state, "pagename")?;
                    found = Some(across(this, state, || {
                        posts.page_by_path(&pagename, b"page")
                    })?);
                }
                match found {
                    Some(page) if truthy(&page) => self.parser.property_of(&page, b"ID")?,
                    _ => PhpValue::Int(0),
                }
            }
        };
        let page_for_posts = self.option_this(this, state, "page_for_posts")?;
        if identical(
            &self.option_this(this, state, "show_on_front")?,
            &string("page"),
        ) && truthy(&page_for_posts)
            && loosely_equal(self.strings(), &reqpage, &page_for_posts)?
        {
            return Ok(());
        }
        let pagename = self.qv(state, "pagename")?;
        let pagename = self.sanitize_basename(this, state, &pagename)?;
        self.set_qv(state, "pagename", pagename)?;
        let pagename = self.qv(state, "pagename")?;
        self.set_qv(state, "name", pagename)?;
        let sql = [b" AND (".as_slice(), &self.posts_table(), b".ID = '%d')"].concat();
        build
            .where_
            .extend(self.prepare_wrapped(&sql, reqpage.clone()));
        let object = across(this, state, || posts.get_post(&reqpage))?;
        if is_object(&object)
            && identical(
                &self.parser.property_of(&object, b"post_type")?,
                &string("attachment"),
            )
        {
            state.flags.is_attachment = Some(PhpValue::Bool(true));
            build.post_type = string("attachment");
            self.set_qv(state, "post_type", string("attachment"))?;
            state.flags.is_page = Some(PhpValue::Bool(true));
            self.set_qv(state, "attachment_id", reqpage)?;
        }
        Ok(())
    }

    /// L2244-L2250: each slug `sanitize_title_for_query()`ed (keys kept), then the unique ones sorted into the
    /// `IN` list; the var keeps the unsorted list for the `post_name__in` order.
    fn post_name_in(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
        names: Vec<(speedyspec_php_serialize::PhpKey, PhpValue)>,
    ) -> Result<(), QueryError> {
        let mut sanitized = Vec::with_capacity(names.len());
        for (key, name) in names {
            sanitized.push((key, self.sanitize_title(this, state, &name)?));
        }
        self.set_qv(state, "post_name__in", PhpValue::Array(sanitized.clone()))?;
        let unique = array_unique(self.strings(), &sanitized)?;
        let sorted = php_sort(self.strings(), &PhpValue::Array(unique))?;
        let list = implode(self.strings(), b"','", &sorted)?;
        build.where_.extend(
            [
                b" AND ".as_slice(),
                &self.posts_table(),
                b".post_name IN ('",
                &list,
                b"')",
            ]
            .concat(),
        );
        Ok(())
    }

    /// `implode( ',', array_map( 'absint', sort( array_unique( array_map( 'absint', $ids ) ) ) ) )`: the `__in` id
    /// lists (L2263-L2266, L2276-L2279).
    fn absint_in_list(&self, ids: &PhpValue) -> Result<Vec<u8>, QueryError> {
        let PhpValue::Array(mapped) = absint_map(ids)? else {
            unreachable!("array_map() answers an array");
        };
        let unique = array_unique(self.strings(), &mapped)?;
        let sorted = php_sort(self.strings(), &PhpValue::Array(unique))?;
        implode(self.strings(), b",", &absint_map(&sorted)?)
    }

    /// `sort( $query_vars[ $name ] )` in place, then `implode( ',', array_map( 'absint', … ) )`: the `__not_in` id
    /// lists (L2268-L2270, L2281-L2283).
    fn sorted_not_in_list(
        &self,
        state: &mut QueryState,
        name: &str,
    ) -> Result<Vec<u8>, QueryError> {
        let ids = self.qv(state, name)?;
        if !matches!(ids, PhpValue::Array(_)) {
            return Err(type_error("sort", 1, "array", "array", &ids));
        }
        let sorted = php_sort(self.strings(), &ids)?;
        self.set_qv(state, name, sorted)?;
        implode(self.strings(), b",", &absint_map(&self.qv(state, name)?)?)
    }

    /// L2257-L2271: `p`, else `post__in`, else `post__not_in`.
    fn post_ids(&self, state: &mut QueryState, build: &mut Build) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let p = self.qv(state, "p")?;
        if truthy(&p) {
            let sql = [b" AND ".as_slice(), &posts, b".ID = %d"].concat();
            build.where_.extend(self.prepare_wrapped(&sql, p));
        } else if truthy(&self.qv(state, "post__in")?) {
            let list = self.absint_in_list(&self.qv(state, "post__in")?)?;
            build
                .where_
                .extend([b" AND ".as_slice(), &posts, b".ID IN (", &list, b")"].concat());
        } else if truthy(&self.qv(state, "post__not_in")?) {
            let list = self.sorted_not_in_list(state, "post__not_in")?;
            build
                .where_
                .extend([b" AND ".as_slice(), &posts, b".ID NOT IN (", &list, b")"].concat());
        }
        Ok(())
    }

    /// L2273-L2284: `post_parent` when numeric, else `post_parent__in`, else `post_parent__not_in`.
    fn post_parents(&self, state: &mut QueryState, build: &mut Build) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let parent = self.qv(state, "post_parent")?;
        if is_numeric(&parent) {
            let sql = [b" AND ".as_slice(), &posts, b".post_parent = %d "].concat();
            build.where_.extend(self.prepare(&sql, &[parent]));
        } else if truthy(&self.qv(state, "post_parent__in")?) {
            let list = self.absint_in_list(&self.qv(state, "post_parent__in")?)?;
            build.where_.extend(
                [
                    b" AND ".as_slice(),
                    &posts,
                    b".post_parent IN (",
                    &list,
                    b")",
                ]
                .concat(),
            );
        } else if truthy(&self.qv(state, "post_parent__not_in")?) {
            let list = self.sorted_not_in_list(state, "post_parent__not_in")?;
            build.where_.extend(
                [
                    b" AND ".as_slice(),
                    &posts,
                    b".post_parent NOT IN (",
                    &list,
                    b")",
                ]
                .concat(),
            );
        }
        Ok(())
    }

    /// Whether the query is singular (`$this->is_singular`).
    pub(super) fn is_singular(state: &QueryState) -> bool {
        on(&state.flags.is_singular)
    }
}

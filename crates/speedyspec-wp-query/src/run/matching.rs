//! `get_posts()`'s search, taxonomy, grouping, MIME type and meta steps (class-wp-query.php L2296-L2407 and
//! L2490-L2506): `$this->parse_search()` and `posts_search`, `$this->parse_tax_query()` and the tax query's SQL, the
//! post types a taxonomy query reaches, the back-compat `taxonomy`/`term`/`cat`/`category_name`/`tag_id` vars,
//! `GROUP BY` the ID, `wp_post_mime_type_where()`, the search, author and MIME conditions appended, the attachment
//! filename join, and the meta query's SQL.
//!
//! Every `$this->tax_query->…` and `$this->meta_query->…` goes through [`QueryThis`], since a hook given `$this`
//! may have replaced the object; a piece of a clause array is read as PHP reads an offset of whatever it holds.

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::on;
use crate::parse::{QueryThis, VarsRef, across};
use crate::php::array::{array_intersect, in_array_strict};
use crate::php::sort::php_sort;
use crate::php::{identical, list, string, string_arg, truthy, type_error};
use crate::walk::offset;

/// `$value[ $a ][ $b ]` as `empty()` reads it: no error for a missing offset or a scalar on the way.
fn empty_at(value: &PhpValue, path: &[PhpKey]) -> bool {
    let mut at = value;
    for key in path {
        match at {
            PhpValue::Array(items) => match items.iter().find(|(k, _)| k == key) {
                Some((_, v)) => at = v,
                None => return true,
            },
            PhpValue::Str(bytes) => {
                // A string offset in `empty()`: an int key reads a byte, any other key none.
                let PhpKey::Int(i) = key else {
                    return true;
                };
                let len = bytes.len() as i64;
                let i = if *i < 0 { len + i } else { *i };
                return !(0..len).contains(&i) || bytes[i as usize] == b'0';
            }
            _ => return true,
        }
    }
    speedyspec_php_serialize::semantics::is_empty(at)
}

/// A string key.
fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

/// The `( $key, $value )` pairs `foreach ( $value as $key => $item )` visits: an array's entries, a plain object's
/// public properties; nothing for anything else (PHP only warns).
fn pairs(value: &PhpValue) -> Vec<(PhpKey, PhpValue)> {
    match value {
        PhpValue::Array(items) => items.clone(),
        PhpValue::Object { properties, .. } => properties
            .iter()
            .filter(|(k, _)| !matches!(k, PhpKey::Str(s) if s.first() == Some(&0)))
            .cloned()
            .collect(),
        _ => Vec::new(),
    }
}

/// An array key as a value (`array_keys()`, and the `foreach` key).
fn key_value(key: &PhpKey) -> PhpValue {
    match key {
        PhpKey::Int(i) => PhpValue::Int(*i),
        PhpKey::Str(s) => PhpValue::Str(s.clone()),
    }
}

impl QueryRunnerApi {
    /// `$query_vars['suppress_filters']`'s truth.
    pub(super) fn suppressed(&self, state: &mut QueryState) -> Result<bool, QueryError> {
        Ok(truthy(&self.qv(state, "suppress_filters")?))
    }

    /// L2296-L2312: `$this->parse_search( $query_vars )` where `s` has a length, then the `posts_search` filter with
    /// `$this` unless filters are suppressed.
    pub(super) fn search(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let s = self.qv(state, "s")?;
        if !string_arg(self.strings(), "strlen", 1, "string", &s)?.is_empty() {
            build.search = PhpValue::Str(this.parse_search(state, VarsRef::Property)?);
        }
        if !self.suppressed(state)? {
            let search = build.search.clone();
            build.search = self.filter_this(this, state, "posts_search", &search, &[])?;
        }
        Ok(())
    }

    /// L2314-L2348: the tax query parsed and its SQL appended on a query that is not singular; on a taxonomy query
    /// without a post type, the searchable types whose taxonomies the query reaches (and the `p2` status join).
    pub(super) fn taxonomies(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if !Self::is_singular(state) {
            this.parse_tax_query(state, VarsRef::Property)?;
            let clauses = this.tax_sql(state)?;
            build
                .join
                .extend(self.text(&offset(&clauses, &key("join"))?)?);
            build
                .where_
                .extend(self.text(&offset(&clauses, &key("where"))?)?);
        }
        if !on(&state.flags.is_tax) {
            return Ok(());
        }
        if speedyspec_php_serialize::semantics::is_empty(&build.post_type) {
            let queried = this.tax_queried_terms(state)?;
            let PhpValue::Array(terms) = &queried else {
                return Err(type_error("array_keys", 1, "array", "array", &queried));
            };
            let taxonomies: Vec<(PhpKey, PhpValue)> = terms
                .iter()
                .enumerate()
                .map(|(i, (k, _))| (PhpKey::Int(i as i64), key_value(k)))
                .collect();
            let mut post_types: Vec<PhpValue> = Vec::new();
            let searchable =
                self.get_post_types(&[(key("exclude_from_search"), PhpValue::Bool(false))])?;
            for (_, name) in searchable {
                let terms = &*self.ports.parser.terms;
                let object_taxonomies = if identical(&name, &string("attachment")) {
                    across(this, state, || terms.taxonomies_for_attachments())?
                } else {
                    across(this, state, || terms.object_taxonomies(&name))?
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
                if !array_intersect(self.strings(), &taxonomies, object_taxonomies)?.is_empty() {
                    post_types.push(name);
                }
            }
            build.post_type = match post_types.len() {
                0 => string("any"),
                1 => post_types.remove(0),
                _ => php_sort(self.strings(), &list(post_types))?,
            };
            build.post_status_join = true;
        } else {
            let types = crate::php::to_array(&*self.ports.parser.objects, build.post_type.clone())?;
            if in_array_strict(&string("attachment"), &types) {
                build.post_status_join = true;
            }
        }
        Ok(())
    }

    /// L2350-L2404: from the tax query's queried terms, `taxonomy` with `term` or `term_id` (the first taxonomy but
    /// `category` and `post_tag`, where `taxonomy` is unset), and `cat` and `category_name` or `tag_id` through
    /// `$this->set()`.
    pub(super) fn queried_term_vars(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let queried = this.tax_queried_terms(state)?;
        if speedyspec_php_serialize::semantics::is_empty(&queried) {
            return Ok(());
        }
        let first_term = [key("terms"), PhpKey::Int(0)];
        if !self.qv_isset(state, "taxonomy")? {
            for (taxonomy, items) in pairs(&queried) {
                if empty_at(&items, &first_term) {
                    continue;
                }
                let taxonomy = key_value(&taxonomy);
                if identical(&taxonomy, &string("category"))
                    || identical(&taxonomy, &string("post_tag"))
                {
                    continue;
                }
                self.set_qv(state, "taxonomy", taxonomy)?;
                let field = offset(&items, &key("field"))?;
                let term = offset(&offset(&items, &key("terms"))?, &PhpKey::Int(0))?;
                if identical(&field, &string("slug")) {
                    self.set_qv(state, "term", term)?;
                } else {
                    self.set_qv(state, "term_id", term)?;
                }
                break;
            }
        }
        let queried = this.tax_queried_terms(state)?;
        for (taxonomy, items) in pairs(&queried) {
            if empty_at(&items, &first_term) {
                continue;
            }
            let taxonomy = key_value(&taxonomy);
            let lookup = |state: &mut QueryState, name: &str| -> Result<PhpValue, QueryError> {
                let field = offset(&items, &key("field"))?;
                let term = offset(&offset(&items, &key("terms"))?, &PhpKey::Int(0))?;
                across(this, state, || {
                    self.ports
                        .parser
                        .terms
                        .get_term_by(&field, &term, name.as_bytes())
                })
            };
            if identical(&taxonomy, &string("category")) {
                let cat = lookup(state, "category")?;
                if truthy(&cat) {
                    let id = self.parser.property_of(&cat, b"term_id")?;
                    this.set(state, &string("cat"), id)?;
                    let slug = self.parser.property_of(&cat, b"slug")?;
                    this.set(state, &string("category_name"), slug)?;
                }
            }
            if identical(&taxonomy, &string("post_tag")) {
                let tag = lookup(state, "post_tag")?;
                if truthy(&tag) {
                    let id = self.parser.property_of(&tag, b"term_id")?;
                    this.set(state, &string("tag_id"), id)?;
                }
            }
        }
        Ok(())
    }

    /// L2406-L2408: `GROUP BY` the ID for a tax or meta query, or a search of attachment filenames.
    pub(super) fn groupby(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let grouped = truthy(&this.tax_queries(state)?)
            || truthy(&this.meta_queries(state)?)
            || on(&state.allow_query_attachment_by_filename);
        if grouped {
            build.groupby = [self.posts_table().as_slice(), b".ID"].concat();
        }
        Ok(())
    }

    /// L2458-L2489: `comment_count`, a number made `array( 'value' => … )`, compared with its operator (`=` for any
    /// other).
    pub(super) fn comment_count(
        &self,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if !self.qv_isset(state, "comment_count")? {
            return Ok(());
        }
        let count_var = self.qv(state, "comment_count")?;
        if crate::php::is_numeric(&count_var) {
            let value = crate::php::cast::int_cast(&count_var);
            self.set_qv(
                state,
                "comment_count",
                PhpValue::Array(vec![(key("value"), PhpValue::Int(value))]),
            )?;
        }
        let count_var = self.qv(state, "comment_count")?;
        if !crate::parse::vars::isset(&count_var, &string("value"))? {
            return Ok(());
        }
        let PhpValue::Array(given) = count_var else {
            return Err(type_error("array_merge", 2, "array", "array", &count_var));
        };
        let mut merged = speedyspec_php_serialize::semantics::array_merge(
            vec![(key("compare"), string("="))],
            given,
        );
        const OPERATORS: [&str; 6] = ["=", "!=", ">", ">=", "<", "<="];
        let compare = merged
            .iter()
            .find(|(k, _)| *k == key("compare"))
            .map_or(PhpValue::Null, |(_, v)| v.clone());
        if !OPERATORS.iter().any(|op| identical(&compare, &string(op))) {
            speedyspec_php_serialize::semantics::set(&mut merged, "compare", string("="));
        }
        self.set_qv(state, "comment_count", PhpValue::Array(merged.clone()))?;
        let compare = merged
            .iter()
            .find(|(k, _)| *k == key("compare"))
            .map_or(PhpValue::Null, |(_, v)| v.clone());
        let value = merged
            .iter()
            .find(|(k, _)| *k == key("value"))
            .map_or(PhpValue::Null, |(_, v)| v.clone());
        let sql = [
            b" AND ".as_slice(),
            &self.posts_table(),
            b".comment_count ",
            &self.text(&compare)?,
            b" %d",
        ]
        .concat();
        build.where_.extend(self.prepare(&sql, &[value]));
        Ok(())
    }

    /// L2492-L2506: `wp_post_mime_type_where()`, the search, author and MIME conditions appended, the attachment
    /// filename join, and the meta query's clauses.
    pub(super) fn mime_and_meta(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if self.qv_isset(state, "post_mime_type")? {
            let types = self.qv(state, "post_mime_type")?;
            if !identical(&types, &string("")) {
                build.whichmimetype = self
                    .ports
                    .mime_types
                    .mime_type_where(&types, &self.posts_table())?;
            }
        }
        let search = self.text(&build.search)?;
        build.where_.extend(search);
        build.where_.extend(build.whichauthor.clone());
        build.where_.extend(build.whichmimetype.clone());
        if on(&state.allow_query_attachment_by_filename) {
            let postmeta = self.ports.parser.wpdb.table_name("postmeta").into_bytes();
            build.join.extend(
                [
                    b" LEFT JOIN ".as_slice(),
                    &postmeta,
                    b" AS sq1 ON ( ",
                    &self.posts_table(),
                    b".ID = sq1.post_id AND sq1.meta_key = '_wp_attached_file' )",
                ]
                .concat(),
            );
        }
        if truthy(&this.meta_queries(state)?) {
            let clauses = this.meta_sql(state, &self.posts_table())?;
            build
                .join
                .extend(self.text(&offset(&clauses, &key("join"))?)?);
            build
                .where_
                .extend(self.text(&offset(&clauses, &key("where"))?)?);
        }
        Ok(())
    }
}

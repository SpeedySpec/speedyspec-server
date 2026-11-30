//! `get_posts()`'s author vars (class-wp-query.php L2410-L2456): `author` split into `author__in` and
//! `author__not_in`, the `NOT IN` and `IN` conditions, and `author_name` (its last path segment, the user by that
//! slug through [`Users`](speedyspec_wp_query_contracts::Users)) as `$whichauthor`.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::vars;
use crate::parse::vars::entry_mut;
use crate::parse::{QueryThis, across};
use crate::php::array::wp_slash;
use crate::php::cast::{absint, int_cast};
use crate::php::ids::{absint_map, wp_parse_id_list};
use crate::php::patterns::LIST;
use crate::php::sort::{array_unique, php_sort};
use crate::php::strings::{str_contains_checked, urldecode};
use crate::php::{append, identical, implode, loosely_equal, string, string_arg, to_array, truthy};

/// `abs( $int )`: `PHP_INT_MIN`'s overflows to a float.
fn abs(n: i64) -> PhpValue {
    n.checked_abs()
        .map_or(PhpValue::Float(-(n as f64)), PhpValue::Int)
}

impl QueryRunnerApi {
    /// L2410-L2456, in order.
    pub(super) fn authors(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        self.author_list(state)?;
        self.author_in(state, build)?;
        self.author_name(this, state, build)
    }

    /// L2412-L2421: `author` (its `urldecode()`d, slashed text) split on commas and white space, each `intval()`
    /// unique and sorted, a positive one appended to `author__in` and a negative one's `abs()` to `author__not_in`;
    /// `author` then the list joined.
    fn author_list(&self, state: &mut QueryState) -> Result<(), QueryError> {
        let author = self.qv(state, "author")?;
        if !truthy(&author) || loosely_equal(self.strings(), &string("0"), &author)? {
            return Ok(());
        }
        let text = string_arg(self.strings(), "urldecode", 1, "string", &author)?;
        self.set_qv(state, "author", wp_slash(&PhpValue::Str(urldecode(&text))))?;
        let author = self.qv(state, "author")?;
        let subject = string_arg(self.strings(), "preg_split", 2, "subject", &author)?;
        let PhpValue::Array(pieces) = LIST.split(&subject)? else {
            unreachable!("preg_split() answers an array");
        };
        let ints: Vec<_> = pieces
            .into_iter()
            .map(|(k, v)| (k, PhpValue::Int(int_cast(&v))))
            .collect();
        let unique = array_unique(self.strings(), &ints)?;
        let sorted = php_sort(self.strings(), &PhpValue::Array(unique))?;
        let PhpValue::Array(authors) = &sorted else {
            unreachable!("sort() answers an array");
        };
        for (_, author) in authors {
            let n = int_cast(author);
            let name = if n > 0 {
                "author__in"
            } else {
                "author__not_in"
            };
            let entry = entry_mut(vars(state), &string(name))?;
            append(entry, abs(n))?;
        }
        let joined = implode(self.strings(), b",", &sorted)?;
        self.set_qv(state, "author", PhpValue::Str(joined))
    }

    /// L2423-L2440: `author__not_in` (`wp_parse_id_list()`, sorted, kept for the cache key), else `author__in`
    /// (an array made unique `absint()`s and sorted).
    fn author_in(&self, state: &mut QueryState, build: &mut Build) -> Result<(), QueryError> {
        let posts = self.posts_table();
        if !self.qv_empty(state, "author__not_in")? {
            let ids = wp_parse_id_list(self.strings(), &self.qv(state, "author__not_in")?)?;
            if crate::php::count(&ids)? > 0 {
                let sorted = php_sort(self.strings(), &ids)?;
                let list = implode(self.strings(), b",", &sorted)?;
                build.where_.extend(
                    [
                        b" AND ".as_slice(),
                        &posts,
                        b".post_author NOT IN (",
                        &list,
                        b") ",
                    ]
                    .concat(),
                );
                self.set_qv(state, "author__not_in", sorted)?;
            }
        } else if !self.qv_empty(state, "author__in")? {
            let given = self.qv(state, "author__in")?;
            if let PhpValue::Array(_) = given {
                let PhpValue::Array(mapped) = absint_map(&given)? else {
                    unreachable!("array_map() answers an array");
                };
                let unique = array_unique(self.strings(), &mapped)?;
                self.set_qv(state, "author__in", PhpValue::Array(unique))?;
                let sorted = php_sort(self.strings(), &self.qv(state, "author__in")?)?;
                self.set_qv(state, "author__in", sorted)?;
            }
            let ids = to_array(&*self.ports.parser.objects, self.qv(state, "author__in")?)?;
            let unique = array_unique(self.strings(), &ids)?;
            let list = implode(self.strings(), b",", &absint_map(&PhpValue::Array(unique))?)?;
            build.where_.extend(
                [
                    b" AND ".as_slice(),
                    &posts,
                    b".post_author IN (",
                    &list,
                    b") ",
                ]
                .concat(),
            );
        }
        Ok(())
    }

    /// L2444-L2456: `author_name`'s last path segment (the one before a trailing slash),
    /// `sanitize_title_for_query()`ed; `author` the ID of the user with that slug (or `get_user_by()`'s answer
    /// where it found none); `$whichauthor` its condition.
    fn author_name(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let name = self.qv(state, "author_name")?;
        if identical(&name, &string("")) {
            return Ok(());
        }
        if str_contains_checked(self.strings(), &name, b"/")? {
            let text = string_arg(self.strings(), "explode", 2, "string", &name)?;
            let parts: Vec<&[u8]> = text.split(|b| *b == b'/').collect();
            let last = parts.last().copied().unwrap_or_default();
            let chosen = if truthy(&PhpValue::Str(last.to_vec())) {
                last
            } else {
                parts[parts.len() - 2]
            };
            self.set_qv(state, "author_name", PhpValue::Str(chosen.to_vec()))?;
        }
        let slug = self.qv(state, "author_name")?;
        let sanitized = across(this, state, || {
            self.ports.parser.formatting.sanitize_title_for_query(&slug)
        })?;
        self.set_qv(state, "author_name", sanitized)?;
        let slug = self.qv(state, "author_name")?;
        let user = across(this, state, || {
            self.ports.parser.users.get_user_by(b"slug", &slug)
        })?;
        self.set_qv(state, "author", user)?;
        let user = self.qv(state, "author")?;
        if truthy(&user) {
            let id = self.parser.property_of(&user, b"ID")?;
            self.set_qv(state, "author", id)?;
        }
        let id = absint(&self.qv(state, "author")?);
        build.whichauthor.extend(
            [
                b" AND (".as_slice(),
                &self.posts_table(),
                b".post_author = ",
                id.to_string().as_bytes(),
                b")",
            ]
            .concat(),
        );
        Ok(())
    }
}

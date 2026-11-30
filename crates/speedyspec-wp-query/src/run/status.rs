//! `get_posts()`'s post type, capabilities and statuses (class-wp-query.php L2597-L2780): the capability post type,
//! `post_password`/`has_password`, `comment_status`, `ping_status`, the post type condition (`any` through
//! `get_post_types()`), the edit and read capabilities, then the status block: the asked statuses (`any` excluding
//! the ones hidden from search, `perm` `readable` and `editable` against the user's capabilities, the `p2` rewrite of
//! a status join), or, for a query that is not singular, each queried type's public, admin-listed and private
//! statuses.
//!
//! The registries are posts-contracts' (`get_post_types()` and `get_post_stati()`, [`wp_filter_object_list()`]'s
//! `and`), each type's object `get_post_type_object()` from the posts seam, and the user's capabilities from
//! [`Users`](speedyspec_wp_query_contracts::Users).
//!
//! [`wp_filter_object_list()`]: crate::php::array::wp_filter_object_list

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::on;
use crate::parse::{QueryThis, across};
use crate::php::array::in_array_strict;
use crate::php::sort::php_sort;
use crate::php::strings::str_replace;
use crate::php::{count, identical, implode, list, reset, string, string_arg, truthy};

/// A string key.
fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

/// A registry filter's arguments.
fn args(pairs: &[(&str, bool)]) -> Vec<(PhpKey, PhpValue)> {
    pairs
        .iter()
        .map(|(name, value)| (key(name), PhpValue::Bool(*value)))
        .collect()
}

/// The values of a registry answer, in order.
fn names(pairs: Vec<(PhpKey, PhpValue)>) -> Vec<PhpValue> {
    pairs.into_iter().map(|(_, v)| v).collect()
}

impl QueryRunnerApi {
    /// `$post_type_object->cap->$name`, null (PHP warns) along a missing step.
    fn cap_of(&self, object: &PhpValue, name: &[u8]) -> Result<PhpValue, QueryError> {
        let cap = self.parser.property_of(object, b"cap")?;
        self.parser.property_of(&cap, name)
    }

    /// L2597-L2640: the capability post type, the password, comment and ping conditions, the post type condition
    /// and the capabilities.
    pub(super) fn post_type_and_caps(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let objects = &*self.ports.parser.posts;
        if matches!(&build.post_type, PhpValue::Array(items) if items.len() > 1) {
            build.post_type_cap = Some(string("multiple_post_type"));
        } else {
            if matches!(build.post_type, PhpValue::Array(_)) {
                build.post_type = reset(&*self.ports.parser.objects, &build.post_type)?;
            }
            let object = objects.post_type_object(&build.post_type)?;
            if !truthy(&object) {
                build.post_type_cap = Some(build.post_type.clone());
            }
            build.post_type_object = Some(object);
        }
        if self.qv_isset(state, "post_password")? {
            let sql = [b" AND ".as_slice(), &posts, b".post_password = %s"].concat();
            let password = self.qv(state, "post_password")?;
            build.where_.extend(self.prepare(&sql, &[password]));
            if self.qv_empty(state, "perm")? {
                self.set_qv(state, "perm", string("readable"))?;
            }
        } else if self.qv_isset(state, "has_password")? {
            let operator: &[u8] = if truthy(&self.qv(state, "has_password")?) {
                b"!="
            } else {
                b"="
            };
            build.where_.extend(
                [
                    b" AND ".as_slice(),
                    &posts,
                    b".post_password ",
                    operator,
                    b" ''",
                ]
                .concat(),
            );
        }
        for status in ["comment_status", "ping_status"] {
            if !self.qv_empty(state, status)? {
                let sql = [
                    b" AND ".as_slice(),
                    &posts,
                    b".",
                    status.as_bytes(),
                    b" = %s ",
                ]
                .concat();
                let value = self.qv(state, status)?;
                build.where_.extend(self.prepare(&sql, &[value]));
            }
        }
        self.post_type_where(state, build)?;
        build.edit_cap = string("edit_post");
        build.read_cap = string("read_post");
        match build.post_type_object.clone().filter(truthy) {
            Some(object) => {
                build.edit_others_cap = self.cap_of(&object, b"edit_others_posts")?;
                build.read_private_cap = self.cap_of(&object, b"read_private_posts")?;
            }
            None => {
                let cap = match &build.post_type_cap {
                    Some(cap) => self.text(cap)?,
                    None => Vec::new(),
                };
                build.edit_others_cap =
                    PhpValue::Str([b"edit_others_".as_slice(), &cap, b"s"].concat());
                build.read_private_cap =
                    PhpValue::Str([b"read_private_".as_slice(), &cap, b"s"].concat());
            }
        }
        let user_id = across(this, state, || {
            self.ports.parser.users.get_current_user_id()
        })?;
        build.user_id = PhpValue::Int(user_id as i64);
        Ok(())
    }

    /// L2626-L2649: `$post_type_where` (`any` the searchable types, or `1=0` with no status at all where there are
    /// none; several types; one; else by the flags), and `$post_type_object` beside it.
    fn post_type_where(&self, state: &mut QueryState, build: &mut Build) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let objects = &*self.ports.parser.posts;
        let in_list = |names: &[u8]| {
            [
                b" AND ".as_slice(),
                &posts,
                b".post_type IN ('",
                names,
                b"')",
            ]
            .concat()
        };
        build.post_type_where = if identical(&build.post_type, &string("any")) {
            let searchable = names(self.get_post_types(&args(&[("exclude_from_search", false)]))?);
            if searchable.is_empty() {
                build.skip_post_status = true;
                b" AND 1=0 ".to_vec()
            } else {
                let mut escaped = Vec::with_capacity(searchable.len());
                for name in &searchable {
                    escaped.push(self.ports.sql.esc_sql(name)?);
                }
                in_list(&implode(self.strings(), b"', '", &list(escaped))?)
            }
        } else if truthy(&build.post_type) && matches!(build.post_type, PhpValue::Array(_)) {
            build.post_type = php_sort(self.strings(), &build.post_type)?;
            let escaped = self.ports.sql.esc_sql(&build.post_type)?;
            in_list(&implode(self.strings(), b"', '", &escaped)?)
        } else if truthy(&build.post_type) {
            let sql = [b" AND ".as_slice(), &posts, b".post_type = %s"].concat();
            let post_type_where = self.prepare(&sql, std::slice::from_ref(&build.post_type));
            build.post_type_object = Some(objects.post_type_object(&build.post_type)?);
            post_type_where
        } else {
            let named = if on(&state.flags.is_attachment) {
                "attachment"
            } else if on(&state.flags.is_page) {
                "page"
            } else {
                "post"
            };
            build.post_type_object = Some(objects.post_type_object(&string(named))?);
            [
                b" AND ".as_slice(),
                &posts,
                b".post_type = '",
                named.as_bytes(),
                b"'",
            ]
            .concat()
        };
        Ok(())
    }

    /// L2665-L2780: the status block.
    pub(super) fn statuses(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if build.skip_post_status {
            build.where_.extend(build.post_type_where.clone());
        } else if !self.qv_empty(state, "post_status")? {
            build.where_.extend(build.post_type_where.clone());
            self.asked_statuses(this, state, build)?;
        } else if !Self::is_singular(state) {
            self.queried_type_statuses(this, state, build)?;
        } else {
            build.where_.extend(build.post_type_where.clone());
        }
        Ok(())
    }

    /// `$wpdb->prepare( "({$wpdb->posts}.post_author = %d ", $user_id ) . 'AND (' . implode( ' OR ', $statuses ) .
    /// '))'`: the statuses limited to the user's own posts.
    fn own_posts(&self, build: &Build, statuses: &[Vec<u8>]) -> Vec<u8> {
        let sql = [b"(".as_slice(), &self.posts_table(), b".post_author = %d "].concat();
        [
            self.prepare(&sql, std::slice::from_ref(&build.user_id))
                .as_slice(),
            b"AND (",
            &statuses.join(b" OR ".as_slice()),
            b"))",
        ]
        .concat()
    }

    /// L2668-L2731: `post_status` given (a list or a comma-separated string), sorted into `$q_status`; `any`
    /// excludes the statuses hidden from search, otherwise each registered status asked for, `private` apart where
    /// `perm` is `readable`; the editable and readable limits by capability; the `p2` rewrite of a status join.
    fn asked_statuses(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let users = &*self.ports.parser.users;
        let given = self.qv(state, "post_status")?;
        let given = if matches!(given, PhpValue::Array(_)) {
            given
        } else {
            let text = string_arg(self.strings(), "explode", 2, "string", &given)?;
            list(
                text.split(|b| *b == b',')
                    .map(|part| PhpValue::Str(part.to_vec()))
                    .collect(),
            )
        };
        build.q_status = php_sort(self.strings(), &given)?;
        let PhpValue::Array(q_status) = build.q_status.clone() else {
            unreachable!("sort() answers an array");
        };
        let (mut r_status, mut p_status, mut e_status) = (Vec::new(), Vec::new(), Vec::new());
        let status_is =
            |op: &str| [posts.as_slice(), b".post_status ", op.as_bytes(), b" %s"].concat();
        if in_array_strict(&string("any"), &q_status) {
            for status in names(self.get_post_stati(&args(&[("exclude_from_search", true)]))?) {
                if !in_array_strict(&status, &q_status) {
                    e_status.push(self.prepare(&status_is("<>"), &[status]));
                }
            }
        } else {
            for status in names(self.get_post_stati(&[])?) {
                if in_array_strict(&status, &q_status) {
                    let clause = self.prepare(&status_is("="), std::slice::from_ref(&status));
                    if identical(&status, &string("private")) {
                        p_status.push(clause);
                    } else {
                        r_status.push(clause);
                    }
                }
            }
        }
        let perm = |me: &Self, state: &mut QueryState, wanted: &str| -> Result<bool, QueryError> {
            Ok(!me.qv_empty(state, "perm")? && identical(&me.qv(state, "perm")?, &string(wanted)))
        };
        if !perm(self, state, "readable")? {
            r_status.append(&mut p_status);
        }
        let mut statuswheres: Vec<Vec<u8>> = Vec::new();
        if !e_status.is_empty() {
            statuswheres
                .push([b"(".as_slice(), &e_status.join(b" AND ".as_slice()), b")"].concat());
        }
        if !r_status.is_empty() {
            if perm(self, state, "editable")?
                && !across(this, state, || {
                    users.current_user_can(&build.edit_others_cap, &[])
                })?
            {
                statuswheres.push(self.own_posts(build, &r_status));
            } else {
                statuswheres
                    .push([b"(".as_slice(), &r_status.join(b" OR ".as_slice()), b")"].concat());
            }
        }
        if !p_status.is_empty() {
            if perm(self, state, "readable")?
                && !across(this, state, || {
                    users.current_user_can(&build.read_private_cap, &[])
                })?
            {
                statuswheres.push(self.own_posts(build, &p_status));
            } else {
                statuswheres
                    .push([b"(".as_slice(), &p_status.join(b" OR ".as_slice()), b")"].concat());
            }
        }
        if build.post_status_join {
            build.join.extend(
                [
                    b" LEFT JOIN ".as_slice(),
                    &posts,
                    b" AS p2 ON (",
                    &posts,
                    b".post_parent = p2.ID) ",
                ]
                .concat(),
            );
            for statuswhere in &mut statuswheres {
                *statuswhere = [
                    b"(".as_slice(),
                    statuswhere,
                    b" OR (",
                    &posts,
                    b".post_status = 'inherit' AND ",
                    &str_replace(&posts, b"p2", statuswhere),
                    b"))",
                ]
                .concat();
            }
        }
        let where_status = statuswheres.join(b" OR ".as_slice());
        if !where_status.is_empty() && where_status != b"0" {
            build
                .where_
                .extend([b" AND (".as_slice(), &where_status, b")"].concat());
        }
        Ok(())
    }

    /// L2732-L2776: for a query that is not singular, each queried type (sorted) with its public statuses, on an
    /// admin screen the protected ones listed among all, and for a logged-in user the private ones (their own posts'
    /// only, without the type's `read_private_posts`).
    fn queried_type_statuses(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        let posts = self.posts_table();
        let users = &*self.ports.parser.users;
        let queried = if identical(&build.post_type, &string("any")) {
            PhpValue::Array(self.get_post_types(&args(&[("exclude_from_search", false)]))?)
        } else if matches!(build.post_type, PhpValue::Array(_)) {
            build.post_type.clone()
        } else if truthy(&build.post_type) {
            list(vec![build.post_type.clone()])
        } else {
            list(vec![string("post")])
        };
        if count(&queried)? == 0 {
            build.where_.extend(b" AND 1=0 ");
            return Ok(());
        }
        let PhpValue::Array(queried) = php_sort(self.strings(), &queried)? else {
            unreachable!("sort() answers an array");
        };
        let mut clauses: Vec<Vec<u8>> = Vec::new();
        for (_, queried_type) in queried {
            let object = self.ports.parser.posts.post_type_object(&queried_type)?;
            let sql = [posts.as_slice(), b".post_type = %s AND ("].concat();
            let mut type_where = [
                b"(".as_slice(),
                &self.prepare(&sql, std::slice::from_ref(&queried_type)),
            ]
            .concat();
            let status_sql = [posts.as_slice(), b".post_status = %s"].concat();
            let public: Vec<Vec<u8>> = names(self.get_post_stati(&args(&[("public", true)]))?)
                .into_iter()
                .map(|status| self.prepare(&status_sql, &[status]))
                .collect();
            type_where.extend(public.join(b" OR ".as_slice()));
            if on(&state.flags.is_admin) {
                let listed = names(self.get_post_stati(&args(&[
                    ("protected", true),
                    ("show_in_admin_all_list", true),
                ]))?);
                let sql = [b" OR ".as_slice(), &posts, b".post_status = %s"].concat();
                for status in listed {
                    type_where.extend(self.prepare(&sql, &[status]));
                }
            }
            if across(this, state, || users.is_user_logged_in())?
                && self
                    .ports
                    .parser
                    .objects
                    .instance_of(&object, "WP_Post_Type")
            {
                build.read_private_cap = self.cap_of(&object, b"read_private_posts")?;
                let readable = [b" \nOR ".as_slice(), &posts, b".post_status = %s"].concat();
                let own = [
                    b" \nOR (".as_slice(),
                    &posts,
                    b".post_author = %d AND ",
                    &posts,
                    b".post_status = %s)",
                ]
                .concat();
                for status in names(self.get_post_stati(&args(&[("private", true)]))?) {
                    let can = across(this, state, || {
                        users.current_user_can(&build.read_private_cap, &[])
                    })?;
                    let clause = if can {
                        self.prepare(&readable, &[status])
                    } else {
                        self.prepare(&own, &[build.user_id.clone(), status])
                    };
                    type_where.extend(clause);
                }
            }
            type_where.extend(b"))");
            clauses.push(type_where);
        }
        build.where_.extend(
            [
                b" AND (".as_slice(),
                &clauses.join(b" OR ".as_slice()),
                b")",
            ]
            .concat(),
        );
        Ok(())
    }
}

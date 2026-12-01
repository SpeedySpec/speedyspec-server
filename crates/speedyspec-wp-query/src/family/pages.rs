//! `get_pages( $args )` (post.php L6772).

use std::cmp::Ordering;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::QueryError;

use super::{Args, PostFamilyApi, array_key, defaults, get, set};
use crate::php::array::{array_diff, in_array_strict};
use crate::php::cast::{absint, int_cast};
use crate::php::ids::wp_parse_id_list;
use crate::php::list::wp_parse_list;
use crate::php::sort::spaceship;
use crate::php::strings::str_replace;
use crate::php::{count, foreach_values, key, list, string, string_arg, to_array, trim, truthy};

/// What the shaping goes on with besides the query's arguments (L6800-L6810).
struct Shape {
    child_of: i64,
    hierarchical: PhpValue,
    parent: PhpValue,
}

impl PostFamilyApi {
    /// `get_pages( $args )` (L6772): `false` for a post type that is not hierarchical or a status that is not
    /// registered; else the pages of a `WP_Query` RC2's arguments build (the sort columns as `orderby`, `include`,
    /// `authors` by ID or login, `parent`, `number`) after the `get_pages_query_args` filter, their descendants of
    /// `child_of` (or the hierarchy) through `get_page_children()`, `exclude_tree` and its descendants left out, and
    /// the `get_pages` filter's answer.
    pub fn get_pages(&self, args: &PhpValue) -> Result<PhpValue, QueryError> {
        let parsed = self.parse_args(
            args,
            defaults(vec![
                ("child_of", PhpValue::Int(0)),
                ("sort_order", string("ASC")),
                ("sort_column", string("post_title")),
                ("hierarchical", PhpValue::Int(1)),
                ("exclude", list(Vec::new())),
                ("include", list(Vec::new())),
                ("meta_key", string("")),
                ("meta_value", string("")),
                ("authors", string("")),
                ("parent", PhpValue::Int(-1)),
                ("exclude_tree", list(Vec::new())),
                ("number", string("")),
                ("offset", PhpValue::Int(0)),
                ("post_type", string("page")),
                ("post_status", string("publish")),
            ]),
        )?;
        let number = int_cast(&get(&parsed, "number"));
        let offset = int_cast(&get(&parsed, "offset"));
        let mut shape = Shape {
            child_of: int_cast(&get(&parsed, "child_of")),
            hierarchical: get(&parsed, "hierarchical"),
            parent: get(&parsed, "parent"),
        };
        // Make sure the post type is hierarchical.
        let hierarchical_types = self
            .runner
            .get_post_types(&[(key("hierarchical"), PhpValue::Bool(true))])?;
        if !in_array_strict(&get(&parsed, "post_type"), &hierarchical_types) {
            return Ok(PhpValue::Bool(false));
        }
        if self.greater(&shape.parent, 0)? && shape.child_of == 0 {
            shape.hierarchical = PhpValue::Bool(false);
        }
        // Make sure we have a valid post status.
        let post_status = self.statuses(&get(&parsed, "post_status"))?;
        if !array_diff(
            self.runner.strings(),
            &post_status,
            &self.runner.get_post_stati(&[])?,
        )?
        .is_empty()
        {
            return Ok(PhpValue::Bool(false));
        }
        let mut query_args = defaults(vec![
            ("orderby", string("post_title")),
            ("order", string("ASC")),
            (
                "post__not_in",
                wp_parse_id_list(self.runner.strings(), &get(&parsed, "exclude"))?,
            ),
            ("meta_key", get(&parsed, "meta_key")),
            ("meta_value", get(&parsed, "meta_value")),
            ("posts_per_page", PhpValue::Int(-1)),
            ("offset", PhpValue::Int(offset)),
            ("post_type", get(&parsed, "post_type")),
            ("post_status", PhpValue::Array(post_status)),
            ("update_post_term_cache", PhpValue::Bool(false)),
            ("update_post_meta_cache", PhpValue::Bool(false)),
            ("ignore_sticky_posts", PhpValue::Bool(true)),
            ("no_found_rows", PhpValue::Bool(true)),
        ]);
        self.include(&parsed, &mut query_args, &mut shape)?;
        self.authors(&parsed, &mut query_args)?;
        self.parent(&mut query_args, &shape)?;
        self.order(&parsed, &mut query_args, number)?;
        let query_args = self.filter(
            "get_pages_query_args",
            &PhpValue::Array(query_args),
            &[&PhpValue::Array(parsed.clone())],
        )?;
        let mut pages = self.run_query(query_args)?;
        let posts = &*self.runner.parser().ports().posts;
        if shape.child_of != 0 || truthy(&shape.hierarchical) {
            pages = posts.page_children(&PhpValue::Int(shape.child_of), &pages)?;
        }
        if truthy(&get(&parsed, "exclude_tree")) {
            pages = self.exclude_tree(&parsed, pages)?;
        }
        self.filter("get_pages", &pages, &[&PhpValue::Array(parsed)])
    }

    /// PHP's loose `$value > $than`.
    fn greater(&self, value: &PhpValue, than: i64) -> Result<bool, QueryError> {
        Ok(spaceship(self.runner.strings(), value, &PhpValue::Int(than))? == Ordering::Greater)
    }

    /// L6795-L6799: the statuses, an array as it is, anything else `explode( ',', $post_status )`.
    fn statuses(&self, post_status: &PhpValue) -> Result<Args, QueryError> {
        if let PhpValue::Array(items) = post_status {
            return Ok(items.clone());
        }
        let text = string_arg(self.runner.strings(), "explode", 2, "string", post_status)?;
        Ok(text
            .split(|b| *b == b',')
            .enumerate()
            .map(|(i, part)| (PhpKey::Int(i as i64), PhpValue::Str(part.to_vec())))
            .collect())
    }

    /// L6826-L6833: `include` as `post__in`, `child_of`, `parent`, `hierarchical`, `post__not_in` and the meta
    /// arguments dropped.
    fn include(
        &self,
        parsed: &Args,
        query_args: &mut Args,
        shape: &mut Shape,
    ) -> Result<(), QueryError> {
        if !truthy(&get(parsed, "include")) {
            return Ok(());
        }
        // Ignore child_of, parent, exclude, meta_key, and meta_value params if using include.
        shape.child_of = 0;
        shape.parent = PhpValue::Int(-1);
        query_args.retain(|(k, _)| {
            ![key("post__not_in"), key("meta_key"), key("meta_value")].contains(k)
        });
        shape.hierarchical = PhpValue::Bool(false);
        let included = wp_parse_id_list(self.runner.strings(), &get(parsed, "include"))?;
        set(query_args, "post__in", included);
        Ok(())
    }

    /// L6835-L6855: `authors` through `wp_parse_list()`, each an ID, or a login `get_user_by()` finds, as
    /// `author__in`.
    fn authors(&self, parsed: &Args, query_args: &mut Args) -> Result<(), QueryError> {
        if !truthy(&get(parsed, "authors")) {
            return Ok(());
        }
        let post_authors = wp_parse_list(self.runner.strings(), &get(parsed, "authors"))?;
        if post_authors.is_empty() {
            return Ok(());
        }
        let users = &*self.runner.parser().ports().users;
        let mut author_in = Vec::new();
        for (_, post_author) in post_authors {
            // Do we have an author id or an author login?
            let post_author = if int_cast(&post_author) == 0 {
                let user = users.get_user_by(b"login", &post_author)?;
                if !truthy(&user) {
                    continue;
                }
                let id = self.property(&user, b"ID")?;
                if !truthy(&id) {
                    continue;
                }
                id
            } else {
                post_author
            };
            author_in.push(PhpValue::Int(int_cast(&post_author)));
        }
        set(query_args, "author__in", list(author_in));
        Ok(())
    }

    /// L6857-L6864: an array `parent` as `post_parent__in` (`absint` of each, where any), else a `parent` of 0 or more
    /// (PHP's loose `>=`) as `post_parent`.
    fn parent(&self, query_args: &mut Args, shape: &Shape) -> Result<(), QueryError> {
        if let PhpValue::Array(_) = &shape.parent {
            let objects = &*self.runner.parser().ports().objects;
            let post_parent_in: Args = to_array(objects, shape.parent.clone())?
                .into_iter()
                .map(|(k, v)| (k, PhpValue::Int(absint(&v))))
                .collect();
            if !post_parent_in.is_empty() {
                set(
                    query_args,
                    "post_parent__in",
                    PhpValue::Array(post_parent_in),
                );
            }
        } else if spaceship(self.runner.strings(), &shape.parent, &PhpValue::Int(0))?
            != Ordering::Less
        {
            set(query_args, "post_parent", shape.parent.clone());
        }
        Ok(())
    }

    /// L6866-L6895: the sort columns (`wp_parse_list()`, each trimmed, `_gmt` dropped from the modified dates) as
    /// `orderby` keys of `sort_order`, `sort_order` as `order` where it is truthy, and `number` as `posts_per_page`
    /// where it is not empty.
    fn order(&self, parsed: &Args, query_args: &mut Args, number: i64) -> Result<(), QueryError> {
        let strings = self.runner.strings();
        let sort_order = get(parsed, "sort_order");
        let mut orderby: Args = Vec::new();
        for (k, field) in wp_parse_list(strings, &get(parsed, "sort_column"))? {
            let mut field = trim(strings, &field)?;
            if field == b"post_modified_gmt" || field == b"modified_gmt" {
                field = str_replace(b"_gmt", b"", &field);
            }
            orderby.push((k, PhpValue::Str(field)));
        }
        if !orderby.is_empty() {
            // array_fill_keys( $orderby, $sort_order ): each column a key, a later one replacing an earlier.
            let mut filled: Args = Vec::new();
            for (_, field) in &orderby {
                let at = array_key(field);
                match filled.iter_mut().find(|(k, _)| *k == at) {
                    Some(slot) => slot.1 = sort_order.clone(),
                    None => filled.push((at, sort_order.clone())),
                }
            }
            set(query_args, "orderby", PhpValue::Array(filled));
        }
        if truthy(&sort_order) {
            set(query_args, "order", sort_order);
        }
        if number != 0 {
            set(query_args, "posts_per_page", PhpValue::Int(number));
        }
        Ok(())
    }

    /// L6926-L6943: the `exclude_tree` pages and their descendants (`get_page_children()` of each, the list read as
    /// `foreach` read it before they were added) left out, by `$pages[ $i ]` for `$i` below the count.
    fn exclude_tree(&self, parsed: &Args, pages: PhpValue) -> Result<PhpValue, QueryError> {
        let strings = self.runner.strings();
        let ports = self.runner.parser().ports();
        let exclude = wp_parse_id_list(strings, &get(parsed, "exclude_tree"))?;
        let mut excluded: Vec<(PhpKey, PhpValue)> = match &exclude {
            PhpValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        for id in foreach_values(&*ports.objects, &exclude)? {
            let children = ports.posts.page_children(&id, &pages)?;
            for child in foreach_values(&*ports.objects, &children)? {
                let at = PhpKey::Int(excluded.len() as i64);
                excluded.push((at, self.property(&child, b"ID")?));
            }
        }
        let num_pages = count(&pages)? as i64;
        let PhpValue::Array(mut items) = pages else {
            return Ok(pages);
        };
        for i in 0..num_pages {
            let at = PhpKey::Int(i);
            let page = items
                .iter()
                .find(|(k, _)| *k == at)
                .map_or(PhpValue::Null, |(_, v)| v.clone());
            if in_array_strict(&self.property(&page, b"ID")?, &excluded) {
                items.retain(|(k, _)| *k != at);
            }
        }
        Ok(PhpValue::Array(items))
    }
}

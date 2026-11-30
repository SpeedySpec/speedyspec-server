//! `generate_cache_key( $args, $sql )` (class-wp-query.php L5055-L5145, 7.2-RC2), byte for byte: the arguments
//! that do not change the result unset, the post type defaulted from the flags (or `any` expanded), the sortable
//! lists sorted, `orderby` defaulted, the placeholder escape removed from every string leaf, `ksort()`, then
//! `wp_query:` and the md5 of `serialize( $args )` and the SQL.

use md5::{Digest, Md5};
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use crate::parse::QueryThis;
use crate::php::array::array_walk_recursive_strings;
use crate::php::cast::absint;
use crate::php::ksort::ksort;
use crate::php::sort::{array_unique, php_sort};
use crate::php::{identical, key, list, string, to_array, truthy, type_error};

/// The arguments `generate_cache_key()` unsets first (L5059-L5067): they do not change the posts.
const UNSET: [&str; 7] = [
    "cache_results",
    "fields",
    "lazy_load_term_meta",
    "update_post_meta_cache",
    "update_post_term_cache",
    "update_menu_item_cache",
    "suppress_filters",
];

/// `$args[ $name ]` where it is present.
fn entry<'v>(args: &'v [(PhpKey, PhpValue)], name: &str) -> Option<&'v PhpValue> {
    let wanted = key(name);
    args.iter().find(|(k, _)| *k == wanted).map(|(_, v)| v)
}

/// `$args[ $name ] = $value`: in place where present, else appended.
fn assign(args: &mut Vec<(PhpKey, PhpValue)>, name: &str, value: PhpValue) {
    let wanted = key(name);
    match args.iter_mut().find(|(k, _)| *k == wanted) {
        Some(slot) => slot.1 = value,
        None => args.push((wanted, value)),
    }
}

/// `isset( $args[ $name ] )`: present and not null.
fn isset(args: &[(PhpKey, PhpValue)], name: &str) -> bool {
    entry(args, name).is_some_and(|v| !matches!(v, PhpValue::Null))
}

impl QueryRunnerApi {
    /// `generate_cache_key( $args, $sql )` (L5055): `state.query_cache_key` set to `wp_query:` and the md5 of the
    /// normalised arguments' `serialize()` (PHP's own for a value holding objects, through the objects port) and the
    /// SQL, both without the placeholder escape; answers the key. `args` that is not an array is PHP's `TypeError`
    /// for the `array` parameter.
    pub(super) fn generate_cache_key_body(
        &self,
        _this: &dyn QueryThis,
        state: &mut QueryState,
        args: &PhpValue,
        sql: &[u8],
    ) -> Result<Vec<u8>, QueryError> {
        let parser = &self.ports.parser;
        let strings = &*parser.strings;
        let objects = &*parser.objects;
        let PhpValue::Array(items) = args else {
            return Err(type_error(
                "WP_Query::generate_cache_key",
                1,
                "args",
                "array",
                args,
            ));
        };
        let mut args = items.clone();
        args.retain(|(k, _)| !UNSET.iter().any(|name| *k == key(name)));

        let post_type = entry(&args, "post_type").cloned();
        if post_type.as_ref().is_none_or(is_empty) {
            let flag = |f: &Option<PhpValue>| f.as_ref().is_some_and(truthy);
            let default = if flag(&state.flags.is_attachment) {
                "attachment"
            } else if flag(&state.flags.is_page) {
                "page"
            } else {
                "post"
            };
            assign(&mut args, "post_type", string(default));
        } else if post_type
            .as_ref()
            .is_some_and(|t| identical(t, &string("any")))
        {
            let searchable =
                self.get_post_types(&[(key("exclude_from_search"), PhpValue::Bool(false))])?;
            assign(
                &mut args,
                "post_type",
                list(searchable.into_iter().map(|(_, name)| name).collect()),
            );
        }
        let post_type = entry(&args, "post_type").cloned().unwrap_or(PhpValue::Null);
        let post_type = PhpValue::Array(to_array(objects, post_type)?);
        // Sort post types to ensure same cache key generation.
        assign(&mut args, "post_type", php_sort(strings, &post_type)?);

        // Sort arrays that can be used for ordering prior to cache key generation.
        for name in ["post__in", "post_parent__in"] {
            if let Some(PhpValue::Array(ids)) = entry(&args, name) {
                let mapped: Vec<(PhpKey, PhpValue)> = ids
                    .iter()
                    .map(|(k, v)| (k.clone(), PhpValue::Int(absint(v))))
                    .collect();
                let unique = PhpValue::Array(array_unique(strings, &mapped)?);
                assign(&mut args, name, php_sort(strings, &unique)?);
            }
        }

        // Sort and unique the 'post_name__in' for cache key generation.
        if let Some(PhpValue::Array(names)) = entry(&args, "post_name__in") {
            let unique = PhpValue::Array(array_unique(strings, names)?);
            assign(&mut args, "post_name__in", php_sort(strings, &unique)?);
        }

        if isset(&args, "post_status") {
            let status = entry(&args, "post_status")
                .cloned()
                .unwrap_or(PhpValue::Null);
            let status = PhpValue::Array(to_array(objects, status)?);
            // Sort post status to ensure same cache key generation.
            assign(&mut args, "post_status", php_sort(strings, &status)?);
        }

        // Add a default orderby value of date to ensure same cache key generation.
        if !isset(&args, "orderby") {
            assign(&mut args, "orderby", string("date"));
        }

        let sql_text = &*self.ports.sql;
        let placeholder = sql_text.placeholder_escape();
        let mut walked = PhpValue::Array(args);
        array_walk_recursive_strings(&mut walked, &mut |value| {
            // `str_contains( $value, $placeholder )`, true for every string when the escape is empty.
            if placeholder.is_empty()
                || value
                    .windows(placeholder.len())
                    .any(|w| w == placeholder.as_slice())
            {
                *value = sql_text.remove_placeholder_escape(value)?;
            }
            Ok(())
        })?;
        let PhpValue::Array(mut args) = walked else {
            unreachable!("the walk keeps the array");
        };

        ksort(&mut args)?;

        // Replace wpdb placeholder in the SQL statement used by the cache key.
        let sql = sql_text.remove_placeholder_escape(sql)?;
        let mut hashed = objects.serialize(&PhpValue::Array(args))?;
        hashed.extend_from_slice(&sql);
        let hex: String = Md5::digest(&hashed)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let cache_key = format!("wp_query:{hex}").into_bytes();
        state.query_cache_key = Some(PhpValue::Str(cache_key.clone()));
        Ok(cache_key)
    }
}

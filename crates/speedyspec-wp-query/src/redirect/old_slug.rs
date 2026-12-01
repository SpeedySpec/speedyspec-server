//! `wp_old_slug_redirect()` (query.php L1104), `_find_post_by_old_slug()` (L1186) and `_find_post_by_old_date()`
//! (L1231), each a Composed Method in RC2's order.

use std::cmp::Ordering;

use speedyspec_php_serialize::semantics::to_array_key;
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_db_contracts::WpValue;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::{GlobalQuery, RedirectApi, conditional_before_query, get_on_null, query_var};
use crate::parse::{QueryThis, across};
use crate::php::cast::int_cast;
use crate::php::sort::spaceship;
use crate::php::{count, identical, md5_hex, reset, string, string_arg, truthy};

/// The `post-queries` key prefix of each lookup (L1209, L1255).
const OLD_SLUG_KEY: &[u8] = b"find_post_by_old_slug:";
const OLD_DATE_KEY: &[u8] = b"find_post_by_old_date:";

/// What `wp_old_slug_redirect()` goes on with after its guess of the post type.
enum Guess {
    /// `return;`: an array of more than one post type.
    Several,
    /// The post type, as RC2 holds it.
    Type(PhpValue),
}

impl RedirectApi {
    /// `wp_old_slug_redirect()` (L1104) on `$wp_query` (`None` where it is not set, so `is_404()` raises its notice
    /// and answers false): `Ok(true)` once it has called `wp_redirect( $link, 301 )`, where RC2 then `exit`s.
    pub fn old_slug_redirect(&self, global: GlobalQuery<'_>) -> Result<bool, QueryError> {
        let Some((this, state)) = global else {
            conditional_before_query(&self.runner, "is_404")?;
            return Ok(false);
        };
        if !this.is_404(state)? || identical(&get(this, state, "name")?, &string("")) {
            return Ok(false);
        }
        let post_type = match self.guess_post_type(this, state)? {
            Guess::Several => return Ok(false),
            Guess::Type(post_type) => post_type,
        };
        // Do not attempt redirect for hierarchical post types.
        if self.is_post_type_hierarchical(&post_type) {
            return Ok(false);
        }
        let mut id = self.old_slug_id(this, state, &post_type)?;
        if !truthy(&id) {
            id = self.old_date_id(this, state, &post_type)?;
        }
        let id = self
            .runner
            .filter_unbound(this, state, "old_slug_redirect_post_id", &id)?;
        if !truthy(&id) {
            return Ok(false);
        }
        let link = self.link(this, state, &id)?;
        let link = self
            .runner
            .filter_unbound(this, state, "old_slug_redirect_url", &link)?;
        if !truthy(&link) {
            return Ok(false);
        }
        let links = &*self.ports.links;
        across(this, state, || links.redirect(&link, 301))?;
        Ok(true)
    }

    /// `_find_post_by_old_slug( $post_type )` (L1186), its answer `(int)` as the contract carries it.
    pub fn find_post_by_old_slug(
        &self,
        global: GlobalQuery<'_>,
        post_type: &PhpValue,
    ) -> Result<i64, QueryError> {
        let (this, state) = on_query(global)?;
        Ok(int_cast(&self.old_slug_id(this, state, post_type)?))
    }

    /// `_find_post_by_old_date( $post_type )` (L1231), its answer `(int)` as the contract carries it.
    pub fn find_post_by_old_date(
        &self,
        global: GlobalQuery<'_>,
        post_type: &PhpValue,
    ) -> Result<i64, QueryError> {
        let (this, state) = on_query(global)?;
        Ok(int_cast(&self.old_date_id(this, state, post_type)?))
    }

    /// L1106-L1124: the post type the query vars name (`post_type`, else `attachment`, `page` or `post`, each
    /// `get_query_var()` as RC2 calls it), an array of one read through `reset()`.
    fn guess_post_type(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Guess, QueryError> {
        let post_type = if truthy(&get(this, state, "post_type")?) {
            get(this, state, "post_type")?
        } else if truthy(&get(this, state, "attachment")?) {
            string("attachment")
        } else if truthy(&get(this, state, "pagename")?) {
            string("page")
        } else {
            string("post")
        };
        if let PhpValue::Array(_) = post_type {
            if count(&post_type)? > 1 {
                return Ok(Guess::Several);
            }
            let objects = &*self.runner.parser().ports().objects;
            return Ok(Guess::Type(reset(objects, &post_type)?));
        }
        Ok(Guess::Type(post_type))
    }

    /// `is_post_type_hierarchical( $post_type )` (post.php L1659): false where `get_post_type_object()` finds no
    /// registered type (a value that is not scalar, or a key with none), else its `hierarchical` property read as a
    /// bool. It runs no PHP.
    fn is_post_type_hierarchical(&self, post_type: &PhpValue) -> bool {
        if !matches!(
            post_type,
            PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Str(_)
        ) {
            return false;
        }
        let Some(key) = to_array_key(post_type) else {
            return false;
        };
        let registered = self.runner.ports().post_types.post_types();
        registered
            .iter()
            .find(|t| registry_key(t.name().as_str()) == key)
            .and_then(|t| t.get("hierarchical"))
            .is_some_and(truthy)
    }

    /// L1146-L1157: `get_permalink( $id )`, then `page/<paged>` where `paged` is more than 1 (PHP's loose `>`), or
    /// `embed` on an embed, each through `trailingslashit()` and `user_trailingslashit()`.
    fn link(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        id: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let links = &*self.ports.links;
        let link = across(this, state, || links.get_permalink(id))?;
        let paged = get(this, state, "paged")?;
        let strings = self.runner.strings();
        // `$paged > 1` is `1 < $paged`: `<=>`'s answer for uncomparable operands (NAN, a failed object cast) is 1
        // either way round, which `>` reads as false.
        let more = converting(this, state, &paged, || {
            spaceship(strings, &PhpValue::Int(1), &paged)
        })?;
        let tail: Vec<u8> = if more == Ordering::Less {
            let paged = get(this, state, "paged")?;
            let mut tail = b"page/".to_vec();
            tail.extend(converting(this, state, &paged, || {
                self.runner.text(&paged)
            })?);
            tail
        } else if this.is_embed(state)? {
            b"embed".to_vec()
        } else {
            return Ok(link);
        };
        // `trailingslashit( $link )` is `rtrim( $link, '/\\' ) . '/'`: `rtrim()`'s `TypeError` for an array.
        let link = converting(this, state, &link, || {
            string_arg(strings, "rtrim", 1, "string", &link)
        })?;
        let mut slashed = links.trailingslashit(&link);
        slashed.extend(tail);
        let slashed = across(this, state, || links.user_trailingslashit(&slashed, b""))?;
        Ok(PhpValue::Str(slashed))
    }

    /// `_find_post_by_old_slug()`'s body (L1186-L1219): its statement, then the salted `post-queries` entry or the
    /// statement's `(int)` answer stored there. The answer is the cached value as it is on a hit.
    fn old_slug_id(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post_type: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let (postmeta, posts) = (self.table("postmeta"), self.runner.posts_table());
        let mut sql = b"SELECT post_id FROM ".to_vec();
        for part in [
            &postmeta[..],
            b", ",
            &posts,
            b" WHERE ID = post_id AND post_type = %s AND meta_key = '_wp_old_slug' AND meta_value = %s",
        ] {
            sql.extend_from_slice(part);
        }
        let name = get(this, state, "name")?;
        let mut query = self.prepare(this, state, &sql, &[post_type, &name])?;
        for (var, clause) in [
            ("year", &b" AND YEAR(post_date) = %d"[..]),
            ("monthnum", b" AND MONTH(post_date) = %d"),
            ("day", b" AND DAYOFMONTH(post_date) = %d"),
        ] {
            if truthy(&get(this, state, var)?) {
                let value = get(this, state, var)?;
                query.extend(self.prepare(this, state, clause, &[&value])?);
            }
        }
        self.cached(this, state, OLD_SLUG_KEY, &query, |api, this, state| {
            api.first_id(this, state, &query)
        })
    }

    /// `_find_post_by_old_date()`'s body (L1231-L1266): with no date var, 0; else its statement, then the salted
    /// `post-queries` entry, or the statement's answer (the old-slug-and-date statement's where it finds none)
    /// stored there.
    fn old_date_id(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        post_type: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        let mut date_query = Vec::new();
        for (var, clause) in [
            ("year", &b" AND YEAR(pm_date.meta_value) = %d"[..]),
            ("monthnum", b" AND MONTH(pm_date.meta_value) = %d"),
            ("day", b" AND DAYOFMONTH(pm_date.meta_value) = %d"),
        ] {
            if truthy(&get(this, state, var)?) {
                let value = get(this, state, var)?;
                date_query.extend(self.prepare(this, state, clause, &[&value])?);
            }
        }
        if date_query.is_empty() {
            return Ok(PhpValue::Int(0));
        }
        let (postmeta, posts) = (self.table("postmeta"), self.runner.posts_table());
        let mut sql = b"SELECT post_id FROM ".to_vec();
        for part in [
            &postmeta[..],
            b" AS pm_date, ",
            &posts,
            b" WHERE ID = post_id AND post_type = %s AND meta_key = '_wp_old_date' AND post_name = %s",
            &date_query,
        ] {
            sql.extend_from_slice(part);
        }
        let name = get(this, state, "name")?;
        let query = self.prepare(this, state, &sql, &[post_type, &name])?;
        self.cached(this, state, OLD_DATE_KEY, &query, |api, this, state| {
            // `$id = (int) $wpdb->get_var( $query ); if ( ! $id )`: the cast first.
            let id = PhpValue::Int(int_cast(&api.first_id(this, state, &query)?));
            if truthy(&id) {
                return Ok(id);
            }
            // Check to see if an old slug matches the old date.
            let mut sql = b"SELECT ID FROM ".to_vec();
            for part in [
                &posts[..],
                b", ",
                &postmeta,
                b" AS pm_slug, ",
                &postmeta,
                b" AS pm_date WHERE ID = pm_slug.post_id AND ID = pm_date.post_id AND post_type = %s AND \
                  pm_slug.meta_key = '_wp_old_slug' AND pm_slug.meta_value = %s AND pm_date.meta_key = '_wp_old_date'",
                &date_query,
            ] {
                sql.extend_from_slice(part);
            }
            let name = get(this, state, "name")?;
            let query = api.prepare(this, state, &sql, &[post_type, &name])?;
            api.first_id(this, state, &query)
        })
    }

    /// L1209-L1218 and L1255-L1264: the `post-queries` entry at `<prefix><md5 of the statement>`, salted with the
    /// `posts` `last_changed`, where one is stored (its data as it is); else `miss`'s answer, stored there.
    fn cached(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        prefix: &[u8],
        query: &[u8],
        miss: impl FnOnce(&Self, &dyn QueryThis, &mut QueryState) -> Result<PhpValue, QueryError>,
    ) -> Result<PhpValue, QueryError> {
        let mut key = prefix.to_vec();
        key.extend(md5_hex(query));
        let cache = self.runner.query_cache();
        // `wp_cache_set_last_changed` may fire, and the object cache may be PHP's: a boundary.
        let last_changed = across(this, state, || cache.get_last_changed("posts"))?;
        let found = across(this, state, || {
            cache.get_salted(&key, "post-queries", &last_changed)
        })?;
        // `wp_cache_get_salted()` answers `$cache['data']`, which `false !== $cache` then reads as a miss.
        if let Some(found) = found.filter(|f| !identical(f, &PhpValue::Bool(false))) {
            return Ok(found);
        }
        let id = PhpValue::Int(int_cast(&miss(self, this, state)?));
        across(this, state, || {
            cache.set_salted(&key, id.clone(), "post-queries", &last_changed)
        })?;
        Ok(id)
    }

    /// `(int) $wpdb->get_var( $query )`'s operand: the first column of the first row, or null.
    fn first_id(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &[u8],
    ) -> Result<PhpValue, QueryError> {
        self.runner
            .get_var(this, state, &PhpValue::Str(query.to_vec()))
    }

    /// `$wpdb->prepare( $query, ...$args )`, a null answer (a bad argument) concatenated as `''`. wpdb's
    /// `_doing_it_wrong()` notices are wpdb's own.
    fn prepare(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        query: &[u8],
        args: &[&PhpValue],
    ) -> Result<Vec<u8>, QueryError> {
        let args: Vec<WpValue> = args.iter().map(|v| to_hook_value(v)).collect();
        let wpdb = &*self.runner.parser().ports().wpdb;
        // `prepare()` raises `_doing_it_wrong()` for a bad placeholder count, whose action runs PHP.
        across(this, state, || {
            Ok(wpdb.prepare(Some(query), &args).unwrap_or_default())
        })
    }

    /// `$wpdb->{$table}`.
    fn table(&self, logical: &str) -> Vec<u8> {
        self.runner
            .parser()
            .ports()
            .wpdb
            .table_name(logical)
            .into_bytes()
    }
}

/// `get_query_var( $name )` on a set `$wp_query`.
fn get(this: &dyn QueryThis, state: &mut QueryState, name: &str) -> Result<PhpValue, QueryError> {
    query_var(&mut Some((this, state)), name)
}

/// A conversion of `value` that runs PHP where it is an object (`__toString()`, a cast's notice): behind a
/// boundary then, plain otherwise.
fn converting<T>(
    this: &dyn QueryThis,
    state: &mut QueryState,
    value: &PhpValue,
    convert: impl FnOnce() -> Result<T, QueryError>,
) -> Result<T, QueryError> {
    if matches!(
        value,
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
    ) {
        across(this, state, convert)
    } else {
        convert()
    }
}

/// `$wp_query` for a lookup: the first `get_query_var()` fails on null where it is not set.
fn on_query(global: GlobalQuery<'_>) -> Result<(&dyn QueryThis, &mut QueryState), QueryError> {
    global.ok_or_else(get_on_null)
}

/// A registry key as PHP holds it: an all-digit name is an int key.
fn registry_key(name: &str) -> PhpKey {
    to_array_key(&PhpValue::Str(name.as_bytes().to_vec()))
        .unwrap_or_else(|| PhpKey::Str(name.as_bytes().to_vec()))
}

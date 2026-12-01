//! `wp_get_random_content_sample_ids()` (L1451), `_wp_random_content_sample_clause()` (L1485) and the four clause
//! filters (L1505-L1625): `posts_where`, `posts_orderby`, `post_limits` and `posts_fields`.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::{GROUP, MINUTE, RandomContentApi, lent};
use crate::parse::QueryThis;
use crate::php::cast::int_cast;
use crate::php::{string, truthy, type_error};
use crate::redirect::GlobalQuery;

/// The sample's size (L1474).
const SAMPLE: usize = 50;

impl RandomContentApi {
    /// `wp_get_random_content_sample_ids()` (L1451): `range( 1, max( 1, $max_id ) )` on a site whose highest post ID
    /// (`max_post_id` in the `random-content` group, else `SELECT MAX(ID)`, cached for ten minutes) is at most 50,
    /// else 50 distinct `wp_rand( 1, $max_id )` draws in the order they first came.
    pub fn sample_ids(&self) -> Result<Vec<i64>, QueryError> {
        self.sample_ids_over(&mut None)
    }

    /// `_wp_random_content_sample_clause( $post_ids )` (L1485): `"{$wpdb->posts}.ID IN (" . implode( ',', array_map(
    /// 'intval', $post_ids ) ) . ')'`, bytes; a value that is not an array is the typed parameter's `TypeError`.
    pub fn sample_clause(&self, post_ids: &PhpValue) -> Result<Vec<u8>, QueryError> {
        let PhpValue::Array(ids) = post_ids else {
            return Err(type_error(
                "_wp_random_content_sample_clause",
                1,
                "post_ids",
                "array",
                post_ids,
            ));
        };
        let mut clause = self.runner.posts_table();
        clause.extend_from_slice(b".ID IN (");
        let ids: Vec<String> = ids.iter().map(|(_, v)| int_cast(v).to_string()).collect();
        clause.extend_from_slice(ids.join(",").as_bytes());
        clause.push(b')');
        Ok(clause)
    }

    /// `wp_random_content_posts_where( $where, $query )` (L1505): `$where` with ` AND ` and the sample's clause on a
    /// random-content query whose `random_sample_ids` is a non-empty array, then `(string)`.
    pub fn posts_where(
        &self,
        where_: &PhpValue,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Vec<u8>, QueryError> {
        let sample_ids = this.get(state, &string("random_sample_ids"), None)?;
        if self.is_random_content_query(this, state)?
            && matches!(sample_ids, PhpValue::Array(_))
            && truthy(&sample_ids)
        {
            // `.=` evaluates its right-hand side (the `intval()`s) before it converts `$where`.
            let clause = self.sample_clause(&sample_ids)?;
            let mut where_ = self.runner.text(where_)?;
            where_.extend_from_slice(b" AND ");
            where_.extend(clause);
            return Ok(where_);
        }
        self.runner.text(where_)
    }

    /// `wp_random_content_posts_orderby( $orderby, $query )` (L1532): `''` on a random-content query, else
    /// `(string) $orderby`.
    pub fn posts_orderby(
        &self,
        orderby: &PhpValue,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Vec<u8>, QueryError> {
        self.unless_random(orderby, b"", this, state)
    }

    /// `wp_random_content_post_limits( $limits, $query )` (L1553): `''` on a random-content query, else
    /// `(string) $limits`.
    pub fn post_limits(
        &self,
        limits: &PhpValue,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Vec<u8>, QueryError> {
        self.unless_random(limits, b"", this, state)
    }

    /// `wp_random_content_posts_fields( $fields, $query )` (L1576): `"{$wpdb->posts}.ID"` on a random-content query,
    /// else `(string) $fields`.
    pub fn posts_fields(
        &self,
        fields: &PhpValue,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Vec<u8>, QueryError> {
        let mut id = self.runner.posts_table();
        id.extend_from_slice(b".ID");
        self.unless_random(fields, &id, this, state)
    }

    /// `random` on a random-content query, else `(string) $value`.
    fn unless_random(
        &self,
        value: &PhpValue,
        random: &[u8],
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<Vec<u8>, QueryError> {
        if self.is_random_content_query(this, state)? {
            return Ok(random.to_vec());
        }
        self.runner.text(value)
    }

    /// `wp_get_random_content_sample_ids()` over `held`: the cache, the statement and each `wp_rand()` boundaries
    /// over the query there.
    pub(crate) fn sample_ids_over(
        &self,
        held: &mut GlobalQuery<'_>,
    ) -> Result<Vec<i64>, QueryError> {
        let cache = self.runner.query_cache();
        let cached = lent(held, || cache.read(b"max_post_id", GROUP))?;
        let max_id = match cached {
            PhpValue::Int(max_id) => max_id,
            _ => {
                let mut sql = b"SELECT MAX(ID) FROM ".to_vec();
                sql.extend(self.runner.posts_table());
                let max_id = int_cast(&self.get_var(held, sql)?);
                lent(held, || {
                    cache.write(b"max_post_id", &PhpValue::Int(max_id), GROUP, 10 * MINUTE)
                })?;
                max_id
            }
        };
        if max_id <= SAMPLE as i64 {
            return Ok((1..=max_id.max(1)).collect());
        }
        let random = &*self.ports.random;
        // One boundary over every draw: the rules change nothing on the query between two `wp_rand()` calls.
        lent(held, || {
            let mut post_ids: Vec<i64> = Vec::with_capacity(SAMPLE);
            while post_ids.len() < SAMPLE {
                let id = random.random_between(1, max_id)?;
                if !post_ids.contains(&id) {
                    post_ids.push(id);
                }
            }
            Ok(post_ids)
        })
    }
}

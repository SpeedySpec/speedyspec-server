//! `wp_random_content_posts_pre_query( $posts, $query )` (L1640): one random eligible post for a random-content
//! query, from the pool an earlier request kept while it is fresh, else from up to three samples, else from a new pool
//! of up to 1000 IDs (kept for ten minutes, one request at a time under a lock, a stale pool used meanwhile).

use std::cmp::Ordering;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::{GROUP, MINUTE, RandomContentApi};
use crate::parse::{QueryThis, across};
use crate::php::array::in_array_strict;
use crate::php::cast::int_cast;
use crate::php::sort::spaceship;
use crate::php::strings::str_replace;
use crate::php::{identical, key, list, md5_hex, string, to_array, truthy};

/// `HOUR_IN_SECONDS`.
const HOUR: i64 = 60 * MINUTE;

/// The pool's size (L1756).
const POOL: usize = 1000;

/// What the pool lookup goes on with (L1659-L1665).
struct Lookup {
    /// `$request`: `$query->request` without the placeholder escape, as it was at the top (L1645), which the first
    /// lookup runs whatever a `get()` after it did to `$this->request`.
    request: Vec<u8>,
    /// `$sample_clause`.
    sample_clause: Vec<u8>,
    /// `$can_resample`.
    can_resample: bool,
    /// `$cache_key`.
    cache_key: Vec<u8>,
    /// `$post_types`.
    post_types: Vec<(PhpKey, PhpValue)>,
}

/// `substr_count( $haystack, $needle )`: the needle's non-overlapping occurrences (the needle not empty).
fn substr_count(haystack: &[u8], needle: &[u8]) -> usize {
    let (mut count, mut at) = (0, 0);
    while at + needle.len() <= haystack.len() {
        if haystack[at..].starts_with(needle) {
            count += 1;
            at += needle.len();
        } else {
            at += 1;
        }
    }
    count
}

/// `isset( $array[ $name ] )`: the entry where it is set and not null.
fn isset<'v>(items: &'v [(PhpKey, PhpValue)], name: &str) -> Option<&'v PhpValue> {
    items
        .iter()
        .find(|(k, _)| *k == key(name))
        .map(|(_, v)| v)
        .filter(|v| !matches!(v, PhpValue::Null))
}

impl RandomContentApi {
    /// `wp_random_content_posts_pre_query( $posts, $query )` (L1640): `$posts` as it is unless it is null, the query
    /// is a random-content one and its `request` a string; else `array( $post )` of one eligible post (published,
    /// with no password, of one of the query's post types), or `array()`.
    pub fn posts_pre_query(
        &self,
        posts: PhpValue,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        if !matches!(posts, PhpValue::Null)
            || !self.is_random_content_query(this, state)?
            || !matches!(state.request, Some(PhpValue::Str(_)))
        {
            return Ok(posts);
        }
        let lookup = self.lookup(this, state)?;
        let mut stale_pool = None;
        if lookup.can_resample {
            match self.cached_pool(this, state, &lookup)? {
                Cached::Answer(answer) => return Ok(answer),
                Cached::Stale(pool) => stale_pool = Some(pool),
                Cached::None => {}
            }
        }
        if let Some(answer) = self.attempts(this, state, &lookup)? {
            return Ok(answer);
        }
        self.new_pool(this, state, &lookup, stale_pool)
    }

    /// L1645-L1665: the request without the placeholder escape, the sample's clause, whether it can resample (the
    /// clause found once), the pool's key (`pool:` and the md5 of the request without the clause) and the post types.
    fn lookup(&self, this: &dyn QueryThis, state: &mut QueryState) -> Result<Lookup, QueryError> {
        let request = self.request(state)?;
        let sample_ids = this.get(state, &string("random_sample_ids"), None)?;
        let sample_clause = if matches!(sample_ids, PhpValue::Array(_)) && truthy(&sample_ids) {
            self.sample_clause(&sample_ids)?
        } else {
            Vec::new()
        };
        let can_resample = !sample_clause.is_empty() && substr_count(&request, &sample_clause) == 1;
        let cache_key = if can_resample {
            let mut key = b"pool:".to_vec();
            key.extend(md5_hex(&str_replace(&sample_clause, b"", &request)));
            key
        } else {
            Vec::new()
        };
        let objects = &*self.runner.parser().ports().objects;
        let post_types = to_array(objects, this.get(state, &string("post_type"), None)?)?;
        Ok(Lookup {
            request,
            sample_clause,
            can_resample,
            cache_key,
            post_types,
        })
    }

    /// `$wpdb->remove_placeholder_escape( $query->request )`.
    fn request(&self, state: &QueryState) -> Result<Vec<u8>, QueryError> {
        let request = match &state.request {
            Some(PhpValue::Str(request)) => request.clone(),
            other => self
                .runner
                .text(other.as_ref().unwrap_or(&PhpValue::Null))?,
        };
        self.runner.ports().sql.remove_placeholder_escape(&request)
    }

    /// `time()`: `Clock::timestamp( now_gmt() )`. A clock whose time cannot be read is an error (the contracts' port
    /// failure, [`QueryError::Hook`]), not 0: a 0 would make every cached pool fresh and keep a new one with `expires`
    /// 600.
    fn time(&self) -> Result<i64, QueryError> {
        let clock = &*self.runner.ports().clock;
        let now = clock.now_gmt();
        clock.timestamp(now.as_bytes()).ok_or_else(|| {
            QueryError::Hook(format!("time(): the clock's time {now:?} cannot be read"))
        })
    }

    /// L1689-L1706: the pool an earlier request kept, while it is fresh (`expires` after `time()`, PHP's loose `>`):
    /// `array()` where it is empty, else a post from it where one is eligible; a pool past its time is the stale one.
    fn cached_pool(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        lookup: &Lookup,
    ) -> Result<Cached, QueryError> {
        let cache = self.runner.query_cache();
        let cached = across(this, state, || cache.read(&lookup.cache_key, GROUP))?;
        let PhpValue::Array(cached) = &cached else {
            return Ok(Cached::None);
        };
        let (Some(post_ids @ PhpValue::Array(_)), Some(expires)) =
            (isset(cached, "post_ids"), isset(cached, "expires"))
        else {
            return Ok(Cached::None);
        };
        let now = PhpValue::Int(self.time()?);
        if spaceship(self.runner.strings(), expires, &now)? != Ordering::Greater {
            return Ok(Cached::Stale(post_ids.clone()));
        }
        // The archive had no eligible posts when the pool was selected.
        if identical(post_ids, &PhpValue::Array(Vec::new())) {
            return Ok(Cached::Answer(list(Vec::new())));
        }
        Ok(match self.select_post(this, state, lookup, post_ids)? {
            Some(post) => Cached::Answer(list(vec![post])),
            None => Cached::None,
        })
    }

    /// L1709-L1727: up to three lookups of the sample's IDs (the second and third on a new sample in the clause's
    /// place), each answering a post where one is eligible; a request that cannot resample gives `array()` after the
    /// first.
    fn attempts(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        lookup: &Lookup,
    ) -> Result<Option<PhpValue>, QueryError> {
        let mut request = lookup.request.clone();
        for attempt in 1..=3 {
            if attempt > 1 {
                let ids = self.sample_ids_over(&mut Some((this, &mut *state)))?;
                let clause =
                    self.sample_clause(&list(ids.into_iter().map(PhpValue::Int).collect()))?;
                request = str_replace(&lookup.sample_clause, &clause, &self.request(state)?);
            }
            let ids = self
                .runner
                .get_col_of(this, state, &PhpValue::Str(request.clone()))?;
            if let Some(post) = self.select_post(this, state, lookup, &ids)? {
                return Ok(Some(list(vec![post])));
            }
            if !lookup.can_resample {
                return Ok(Some(list(Vec::new())));
            }
        }
        Ok(None)
    }

    /// L1729-L1783: the lock (`wp_cache_add()`); without it, the stale pool where there is one; else a new pool of up
    /// to 1000 IDs in random order, the sample's clause replaced by `1=1` and the password clause removed where it is
    /// found once, kept for ten minutes (`array()` where it found no eligible post and was not full), the lock released.
    fn new_pool(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        lookup: &Lookup,
        stale_pool: Option<PhpValue>,
    ) -> Result<PhpValue, QueryError> {
        let cache = self.runner.query_cache();
        let mut lock_key = lookup.cache_key.clone();
        lock_key.extend_from_slice(b":lock");
        let has_lock = across(this, state, || {
            cache.add(&lock_key, &PhpValue::Int(1), GROUP, MINUTE)
        })?;
        if !has_lock && let Some(stale_pool) = &stale_pool {
            if let Some(post) = self.select_post(this, state, lookup, stale_pool)? {
                return Ok(list(vec![post]));
            }
            if identical(stale_pool, &PhpValue::Array(Vec::new())) {
                return Ok(list(Vec::new()));
            }
        }
        let mut request = str_replace(&lookup.sample_clause, b"1=1", &self.request(state)?);
        let mut password_clause = b" AND ".to_vec();
        password_clause.extend(self.runner.posts_table());
        password_clause.extend_from_slice(b".post_password = ''");
        if substr_count(&request, &password_clause) == 1 {
            request = str_replace(&password_clause, b"", &request);
        }
        request.extend_from_slice(b" ORDER BY RAND() LIMIT 1000");
        let ids = self
            .runner
            .get_col_of(this, state, &PhpValue::Str(request))?;
        let mut pool = list(
            crate::php::foreach_values(&crate::PlainObjects, &ids)?
                .iter()
                .map(|id| PhpValue::Int(int_cast(id)))
                .collect(),
        );
        let post = self.select_post(this, state, lookup, &pool)?;
        if post.is_none() && crate::php::count(&pool)? < POOL {
            pool = list(Vec::new());
        }
        let entry = PhpValue::Array(vec![
            (key("post_ids"), pool),
            (key("expires"), PhpValue::Int(self.time()? + 10 * MINUTE)),
        ]);
        across(this, state, || {
            cache.write(&lookup.cache_key, &entry, GROUP, HOUR)
        })?;
        if has_lock {
            across(this, state, || cache.delete(&lock_key, GROUP))?;
        }
        Ok(post.map_or(list(Vec::new()), |post| list(vec![post])))
    }

    /// `$select_post( $post_ids )` (L1667-L1684): the IDs shuffled, then the first whose `get_post( (int) $id )` is a
    /// published `WP_Post` with no password and one of the query's post types (strict `in_array()`).
    fn select_post(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        lookup: &Lookup,
        post_ids: &PhpValue,
    ) -> Result<Option<PhpValue>, QueryError> {
        let ports = self.runner.parser().ports();
        let ids = crate::php::foreach_values(&*ports.objects, post_ids)?;
        let ids = self.ports.random.shuffle(ids);
        let posts = &*ports.posts;
        // One boundary over the walk: the rules change nothing on the query between two `get_post()` calls.
        across(this, state, || {
            for id in ids {
                let id = PhpValue::Int(int_cast(&id));
                let post = posts.get_post(&id)?;
                if !ports.objects.instance_of(&post, "WP_Post") {
                    continue;
                }
                let read = |name: &[u8]| self.runner.parser().property_of(&post, name);
                if identical(&read(b"post_status")?, &string("publish"))
                    && identical(&read(b"post_password")?, &string(""))
                    && in_array_strict(&read(b"post_type")?, &lookup.post_types)
                {
                    return Ok(Some(post));
                }
            }
            Ok(None)
        })
    }
}

/// What the cached pool answers.
enum Cached {
    /// The answer, from a fresh pool.
    Answer(PhpValue),
    /// The pool's IDs, past their time.
    Stale(PhpValue),
    /// Nothing to answer from.
    None,
}

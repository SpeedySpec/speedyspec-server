//! The comment feed of a query that is not singular (class-wp-query.php L2838-L2944): its `JOIN`, `WHERE` and
//! `GROUP BY` in the archive-or-search shape or the front's, the five `comment_feed_*` filters, `LIMIT %d` of
//! `posts_per_rss`, the comment IDs from the salted `comment-queries` cache (salt: the `comment` and `posts`
//! `last_changed`) or `$wpdb->get_col()` (Table Data Gateway), the comments through [`Comments::feed_comments`]
//! (`_prime_comment_caches()` and `array_map( 'get_comment' )`), and the posts' `WHERE` rewritten to their IDs.
//!
//! [`Comments::feed_comments`]: speedyspec_wp_query_contracts::Comments::feed_comments

use md5::{Digest, Md5};
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue, to_hook_value};
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError};
use speedyspec_wp_hooks_contracts::{Count, HookName};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::vars::on;
use crate::hooks::hook_error;
use crate::parse::QueryThis;
use crate::php::cast::int_cast;
use crate::php::{identical, list, string, truthy, type_error};

/// The comment types the feed leaves out (L2841, L2845).
const NOT_INTERNAL: &[u8] = b".comment_type NOT IN ( 'note', 'reaction' )";

/// `md5( $text )` as lowercase hex.
fn md5_hex(text: &[u8]) -> Vec<u8> {
    Md5::digest(text)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        .into_bytes()
}

impl QueryRunnerApi {
    /// `$wpdb->comments`.
    fn comments_table(&self) -> Vec<u8> {
        self.ports.parser.wpdb.table_name("comments").into_bytes()
    }

    /// `$wpdb->get_col( $query )`: the first column of each row, a string or null, as a list. A failed statement
    /// answers `array()`, as wpdb's does; a `query` filter callback that threw is the hook's error.
    pub(super) fn get_col(&self, sql: &[u8]) -> Result<Vec<PhpValue>, QueryError> {
        match self.ports.parser.wpdb.query_bytes(sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows
                .iter()
                .map(|row| match row.fields.first() {
                    // wpdb's `get_col()` reads each value through `get_var()`, which answers null for `''`.
                    Some((_, Some(bytes))) if !bytes.is_empty() => PhpValue::Str(bytes.clone()),
                    _ => PhpValue::Null,
                })
                .collect()),
            Ok(_) => Ok(Vec::new()),
            Err(WpDbError::Hook(e)) => Err(QueryError::Hook(e.message)),
            Err(_) => Ok(Vec::new()),
        }
    }

    /// `wp_cache_get_last_changed( $group )`, a decision-4 boundary: where `wp_cache_set_last_changed` is hooked, a
    /// callback may read `$GLOBALS['wp_query']`, so `this` writes the state to the object first and reads it back.
    pub(super) fn last_changed(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        group: &str,
    ) -> Result<PhpValue, QueryError> {
        let hooked = !self
            .ports
            .parser
            .hooks
            .skip_if_empty(&HookName::from("wp_cache_set_last_changed"), Count::Actions)
            .map_err(hook_error)?;
        if !hooked {
            return self.query_cache().get_last_changed(group);
        }
        this.before_hook(state, None)?;
        let changed = self.query_cache().get_last_changed(group);
        let read = this.after_hook(state, None);
        let changed = changed?;
        read?;
        Ok(changed)
    }

    /// `$wpdb->prepare( $query, array( $value ) )`, null where wpdb answers null (as `prepare()` returns it).
    fn prepare_value(&self, query: &[u8], value: PhpValue) -> PhpValue {
        let args = [to_hook_value(&list(vec![value]))];
        self.ports
            .parser
            .wpdb
            .prepare(Some(query), &args)
            .map_or(PhpValue::Null, PhpValue::Str)
    }

    /// L2838-L2944: a comment feed that is not singular.
    pub(super) fn comment_feed(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &mut Build,
    ) -> Result<(), QueryError> {
        if !on(&state.flags.is_comment_feed) || on(&state.flags.is_singular) {
            return Ok(());
        }
        let (posts, comments) = (self.posts_table(), self.comments_table());
        let on_posts = [
            b"JOIN ".as_slice(),
            &posts,
            b" ON ( ",
            &comments,
            b".comment_post_ID = ",
            &posts,
            b".ID )",
        ]
        .concat();
        let (cjoin, cwhere, cgroupby) = if on(&state.flags.is_archive) || on(&state.flags.is_search)
        {
            let join = self.text(&build.clauses.join)?;
            let where_ = self.text(&build.clauses.r#where)?;
            (
                [on_posts.as_slice(), b" ", &join, b" "].concat(),
                [
                    b"WHERE comment_approved = '1' AND ".as_slice(),
                    &comments,
                    NOT_INTERNAL,
                    b" ",
                    &where_,
                ]
                .concat(),
                [comments.as_slice(), b".comment_id"].concat(),
            )
        } else {
            (
                on_posts,
                [
                    b"WHERE ( post_status = 'publish' OR ( post_status = 'inherit' AND post_type = 'attachment' ) ) AND comment_approved = '1' AND ".as_slice(),
                    &comments,
                    NOT_INTERNAL,
                ]
                .concat(),
                Vec::new(),
            )
        };
        let (mut cjoin, mut cwhere, mut cgroupby) = (
            PhpValue::Str(cjoin),
            PhpValue::Str(cwhere),
            PhpValue::Str(cgroupby),
        );
        // Undefined under `suppress_filters`, so `empty()` of each is true.
        let (mut corderby, mut climits) = (None, None);
        if self.filtering(state)? {
            cjoin = self.filter_this(this, state, "comment_feed_join", &cjoin, &[])?;
            cwhere = self.filter_this(this, state, "comment_feed_where", &cwhere, &[])?;
            cgroupby = self.filter_this(this, state, "comment_feed_groupby", &cgroupby, &[])?;
            corderby = Some(self.filter_this(
                this,
                state,
                "comment_feed_orderby",
                &string("comment_date_gmt DESC"),
                &[],
            )?);
            let per_rss = self.option("posts_per_rss")?;
            let prepared = self.prepare_value(b"LIMIT %d", per_rss);
            climits = Some(self.filter_this(this, state, "comment_feed_limits", &prepared, &[])?);
        }
        let cgroupby = if is_empty(&cgroupby) {
            Vec::new()
        } else {
            [b"GROUP BY ".as_slice(), &self.text(&cgroupby)?].concat()
        };
        let corderby = match corderby {
            Some(v) if !is_empty(&v) => [b"ORDER BY ".as_slice(), &self.text(&v)?].concat(),
            _ => Vec::new(),
        };
        let climits = climits
            .filter(|v| !is_empty(v))
            .unwrap_or(PhpValue::Str(Vec::new()));

        let comments_request = [
            b"SELECT ".as_slice(),
            &self.text(&build.clauses.distinct)?,
            b" ",
            &comments,
            b".comment_ID FROM ",
            &comments,
            b" ",
            &self.text(&cjoin)?,
            b" ",
            &self.text(&cwhere)?,
            b" ",
            &cgroupby,
            b" ",
            &corderby,
            b" ",
            &self.text(&climits)?,
        ]
        .concat();

        let last_changed = list(vec![
            self.last_changed(this, state, "comment")?,
            self.last_changed(this, state, "posts")?,
        ]);
        self.feed_comments_of(this, state, &comments_request, &last_changed)?;

        let mut post_ids = Vec::new();
        if let Some(PhpValue::Array(held)) = &state.comments {
            for (_, comment) in held {
                let id = int_cast(&self.parser.property_of(comment, b"comment_post_ID")?);
                post_ids.push(id.to_string());
            }
        }
        let post_ids = post_ids.join(",").into_bytes();
        build.clauses.join = PhpValue::Str(Vec::new());
        build.clauses.r#where = if truthy(&PhpValue::Str(post_ids.clone())) {
            PhpValue::Str([b"AND ".as_slice(), &posts, b".ID IN (", &post_ids, b") "].concat())
        } else {
            string("AND 0")
        };
        Ok(())
    }
    /// L2917-L2928 and L3583-L3599: the comment IDs from the salted `comment-queries` cache (`comment_feed:<md5>`)
    /// or `$wpdb->get_col()`, stored on a miss; then the comments through [`Comments::feed_comments`] as
    /// `$this->comments` (keys kept, as `array_map()` of one array keeps them) and `comment_count`.
    ///
    /// [`Comments::feed_comments`]: speedyspec_wp_query_contracts::Comments::feed_comments
    fn feed_comments_of(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        comments_request: &[u8],
        last_changed: &PhpValue,
    ) -> Result<(), QueryError> {
        let key = md5_hex(comments_request);
        let cache_key = [b"comment_feed:".as_slice(), &key].concat();
        let cache = self.query_cache();
        let comment_ids = match cache.get_salted(&cache_key, "comment-queries", last_changed)? {
            Some(ids) if !identical(&ids, &PhpValue::Bool(false)) => ids,
            _ => {
                let ids = list(self.get_col(comments_request)?);
                cache.set_salted(&cache_key, ids.clone(), "comment-queries", last_changed)?;
                ids
            }
        };
        // `_prime_comment_caches( $comment_ids )` first reads them with `array_filter()`.
        let PhpValue::Array(entries) = comment_ids else {
            return Err(type_error(
                "array_filter",
                1,
                "array",
                "array",
                &comment_ids,
            ));
        };
        let ids: Vec<PhpValue> = entries.iter().map(|(_, v)| v.clone()).collect();
        let objects = self.ports.comments.feed_comments(&ids)?;
        let kept: Vec<(PhpKey, PhpValue)> =
            entries.into_iter().map(|(k, _)| k).zip(objects).collect();
        let count = kept.len();
        state.comments = Some(PhpValue::Array(kept));
        this.replaced("comments");
        state.comment_count = Some(PhpValue::Int(count as i64));
        Ok(())
    }

    /// L3555-L3600: the comment feed of a singular query with posts. Its five `comment_feed_*` filters run under
    /// `suppress_filters` too (RC2 does not guard them here); the `WHERE` is the first post's comments, and the salt
    /// is the `comment` `last_changed` alone.
    pub(super) fn singular_comment_feed(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let flags = &state.flags;
        if !truthy(state.posts.as_ref().unwrap_or(&PhpValue::Null))
            || !on(&flags.is_comment_feed)
            || !on(&flags.is_singular)
        {
            return Ok(());
        }
        let comments = self.comments_table();
        let cjoin = self.filter_this(this, state, "comment_feed_join", &string(""), &[])?;
        let first = crate::parse::vars::read(
            state.posts.as_ref().unwrap_or(&PhpValue::Null),
            &PhpValue::Int(0),
        )?;
        let id = self.parser.property_of(&first, b"ID")?;
        let where_sql = [
            b"WHERE comment_post_ID = '%d' AND comment_approved = '1' AND ".as_slice(),
            &comments,
            NOT_INTERNAL,
        ]
        .concat();
        let prepared = self
            .ports
            .parser
            .wpdb
            .prepare(Some(&where_sql), &[to_hook_value(&id)])
            .map_or(PhpValue::Null, PhpValue::Str);
        let cwhere = self.filter_this(this, state, "comment_feed_where", &prepared, &[])?;
        let cgroupby = self.filter_this(this, state, "comment_feed_groupby", &string(""), &[])?;
        let cgroupby = if is_empty(&cgroupby) {
            Vec::new()
        } else {
            [b"GROUP BY ".as_slice(), &self.text(&cgroupby)?].concat()
        };
        let corderby = self.filter_this(
            this,
            state,
            "comment_feed_orderby",
            &string("comment_date_gmt DESC"),
            &[],
        )?;
        let corderby = if is_empty(&corderby) {
            Vec::new()
        } else {
            [b"ORDER BY ".as_slice(), &self.text(&corderby)?].concat()
        };
        let per_rss = self.option_this(this, state, "posts_per_rss")?;
        let climits = self.prepare_value(b"LIMIT %d", per_rss);
        let climits = self.filter_this(this, state, "comment_feed_limits", &climits, &[])?;
        let comments_request = [
            b"SELECT ".as_slice(),
            &comments,
            b".comment_ID FROM ",
            &comments,
            b" ",
            &self.text(&cjoin)?,
            b" ",
            &self.text(&cwhere)?,
            b" ",
            &cgroupby,
            b" ",
            &corderby,
            b" ",
            &self.text(&climits)?,
        ]
        .concat();
        let last_changed = self.last_changed(this, state, "comment")?;
        self.feed_comments_of(this, state, &comments_request, &last_changed)
    }
}

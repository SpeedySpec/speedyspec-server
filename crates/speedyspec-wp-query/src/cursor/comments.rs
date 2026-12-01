//! The comment loop: `next_comment()`, `the_comment()`, `have_comments()` and `rewind_comments()`
//! (class-wp-query.php L3922-L3983). No hook here is given `$this`: `comment_loop_start` is a decision-4 boundary.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookName;
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::{QueryLoopApi, value};
use crate::hooks::hook_error;
use crate::parse::{QueryThis, hooked_call};
use crate::php::{identical, increment, plus_one};

/// `next_comment()` (L3922) and `the_comment()` (L3937).
pub const NEXT_COMMENT_FIELDS: &[&str] = &["current_comment", "comments", "comment"];

/// `the_comment()` (L3937): `$this->next_comment()`'s.
pub const THE_COMMENT_FIELDS: &[&str] = NEXT_COMMENT_FIELDS;

/// `rewind_comments()` (L3978).
pub const REWIND_COMMENTS_FIELDS: &[&str] =
    &["current_comment", "comment_count", "comments", "comment"];

/// `have_comments()` (L3963): `$this->rewind_comments()`'s.
pub const HAVE_COMMENTS_FIELDS: &[&str] = REWIND_COMMENTS_FIELDS;

impl QueryLoopApi {
    /// `next_comment()` (L3922): `++$this->current_comment`, then `$this->comment = $this->comments[ … ]`, and that
    /// comment (null past the end; PHP warns). It calls nothing a subclass can override.
    ///
    /// Its fields, the properties it reads and writes: [`NEXT_COMMENT_FIELDS`].
    pub fn next_comment_with(
        &self,
        _this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<PhpValue, QueryError> {
        let current = increment(&value(&state.current_comment))?;
        state.current_comment = Some(current.clone());
        let comment = self.offset(&value(&state.comments), &current)?;
        state.comment = Some(comment.clone());
        Ok(comment)
    }

    /// `the_comment()` (L3937): `global $comment`, then the global `$comment` set to `$this->next_comment()`'s answer, then the
    /// `comment_loop_start` action (no arguments) at `0 === current_comment`.
    ///
    /// Its fields, the properties it reads and writes: [`THE_COMMENT_FIELDS`].
    pub fn the_comment_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        self.declare_globals(this, state, &["comment"])?;
        let comment = this.next_comment(state)?;
        self.set_global(this, state, "comment", comment)?;
        if identical(&PhpValue::Int(0), &value(&state.current_comment)) {
            let hooks = self.hooks();
            hooked_call(this, state, hooks, &["comment_loop_start"], || {
                hooks
                    .do_action(&HookName::from("comment_loop_start"), Vec::new())
                    .map_err(hook_error)
            })?;
        }
        Ok(())
    }

    /// `have_comments()` (L3963): `true` while `current_comment + 1 < comment_count`; at the end (strictly
    /// `current_comment + 1 === comment_count`) `$this->rewind_comments()`; then `false`.
    ///
    /// Its fields, the properties it reads and writes: [`HAVE_COMMENTS_FIELDS`].
    pub fn have_comments_with(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        let count = value(&state.comment_count);
        if self.less(&plus_one(&value(&state.current_comment))?, &count)? {
            return Ok(true);
        } else if identical(&plus_one(&value(&state.current_comment))?, &count) {
            this.rewind_comments(state)?;
        }
        Ok(false)
    }

    /// `rewind_comments()` (L3978): `current_comment` back to `-1`, and `comment` to `comments[0]` where
    /// `comment_count > 0`. It calls nothing a subclass can override.
    ///
    /// Its fields, the properties it reads and writes: [`REWIND_COMMENTS_FIELDS`].
    pub fn rewind_comments_with(
        &self,
        _this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        state.current_comment = Some(PhpValue::Int(-1));
        if self.greater(&value(&state.comment_count), &PhpValue::Int(0))? {
            state.comment = Some(self.offset(&value(&state.comments), &PhpValue::Int(0))?);
        }
        Ok(())
    }
}

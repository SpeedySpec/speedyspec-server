//! The singular checks (class-wp-query.php L3505-L3553): the first post's status (`get_post_status()` through
//! [`PostObjects::post_status`](speedyspec_wp_query_contracts::PostObjects::post_status)), an unattached attachment
//! flipping the flags, and, for a status not asked for, `get_post_status_object()` (posts-contracts'
//! `PostStatuses::status`, its `public`, `protected` and `private` read through `PostStatusObject::get`) deciding
//! with `is_user_logged_in()` and `current_user_can( $cap, $id )` whether the post stays, a protected one becoming a
//! preview dated `current_time( 'mysql' )` (unless it is `future`); then the `the_preview` filter (given `$this`,
//! under `suppress_filters` too) and `get_post()` of its answer.
//!
//! `$this->posts[0]->post_date = …` writes the object the posts hold. A post object is shared by handle in PHP, so
//! the same object in `$unfiltered_posts` changes with it; a plain object here is a value, so the write is made to
//! each entry of `$unfiltered_posts` identical to it as well (identity as equality, as a plain value can say it).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::QueryRunnerApi;
use super::build::Build;
use super::execute::Execution;
use super::vars::on;
use crate::parse::vars::read;
use crate::parse::{QueryThis, across};
use crate::php::array::in_array_strict;
use crate::php::cast::int_cast;
use crate::php::{identical, string, truthy};

impl QueryRunnerApi {
    /// `$this->posts[0]`, as PHP reads the offset.
    fn first_post(state: &QueryState) -> Result<PhpValue, QueryError> {
        read(&Self::posts_of(state), &PhpValue::Int(0))
    }

    /// `$this->posts[0] = $value` (an array's entry 0, set or appended).
    fn set_first_post(state: &mut QueryState, value: PhpValue) {
        if let Some(PhpValue::Array(items)) = state.posts.as_mut() {
            match items.iter_mut().find(|(k, _)| *k == PhpKey::Int(0)) {
                Some(slot) => slot.1 = value,
                None => items.push((PhpKey::Int(0), value)),
            }
        }
    }

    /// `current_user_can( $cap, $this->posts[0]->ID )`, a decision-4 boundary.
    fn can_first(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        cap: &PhpValue,
    ) -> Result<bool, QueryError> {
        let id = self.parser.property_of(&Self::first_post(state)?, b"ID")?;
        across(this, state, || {
            self.ports.parser.users.current_user_can(cap, &[id])
        })
    }

    /// `get_post_status_object( $status )` (post.php L1536): null for a status that is not a string or not
    /// registered; else the registered object's `public`, `protected` and `private` truths.
    fn status_object(&self, status: &PhpValue) -> Option<[bool; 3]> {
        let PhpValue::Str(name) = status else {
            return None;
        };
        // The registry is keyed by `&str` (posts-contracts): a status that is not UTF-8 names no registered status.
        let name = std::str::from_utf8(name).ok()?;
        let object = self.ports.post_statuses.status(name)?;
        let flag = |name: &str| object.get(name).is_some_and(truthy);
        Some([flag("public"), flag("protected"), flag("private")])
    }

    /// L3505-L3553.
    pub(super) fn singular_checks(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        build: &Build,
        run: &mut Execution,
    ) -> Result<(), QueryError> {
        let flags = &state.flags;
        if !truthy(&Self::posts_of(state)) || !(on(&flags.is_single) || on(&flags.is_page)) {
            return Ok(());
        }
        let first = Self::first_post(state)?;
        let status = across(this, state, || self.ports.parser.posts.post_status(&first))?;
        let first = Self::first_post(state)?;
        if identical(
            &string("attachment"),
            &self.parser.property_of(&first, b"post_type")?,
        ) && int_cast(&self.parser.property_of(&first, b"post_parent")?) == 0
        {
            state.flags.is_page = Some(PhpValue::Bool(false));
            state.flags.is_single = Some(PhpValue::Bool(true));
            state.flags.is_attachment = Some(PhpValue::Bool(true));
        }
        let asked = match &build.q_status {
            PhpValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        if !in_array_strict(&status, &asked) {
            match self.status_object(&status) {
                Some([public, protected, private]) if !public => {
                    if !across(this, state, || self.ports.parser.users.is_user_logged_in())? {
                        Self::set_posts(this, state, PhpValue::Array(Vec::new()));
                    } else if protected {
                        if !self.can_first(this, state, &build.edit_cap)? {
                            Self::set_posts(this, state, PhpValue::Array(Vec::new()));
                        } else {
                            state.flags.is_preview = Some(PhpValue::Bool(true));
                            if !identical(&string("future"), &status) {
                                let now = across(this, state, || self.current_time_mysql())?;
                                self.date_first_post(state, run, PhpValue::Str(now))?;
                            }
                        }
                    } else if private {
                        if !self.can_first(this, state, &build.read_cap)? {
                            Self::set_posts(this, state, PhpValue::Array(Vec::new()));
                        }
                    } else {
                        Self::set_posts(this, state, PhpValue::Array(Vec::new()));
                    }
                }
                Some(_) => {}
                None => {
                    if !self.can_first(this, state, &build.edit_cap)? {
                        Self::set_posts(this, state, PhpValue::Array(Vec::new()));
                    }
                }
            }
        }
        if on(&state.flags.is_preview)
            && truthy(&Self::posts_of(state))
            && self.can_first(this, state, &build.edit_cap)?
        {
            let first = Self::first_post(state)?;
            let preview = self.filter_this(this, state, "the_preview", &first, &[])?;
            let post = across(this, state, || self.ports.parser.posts.get_post(&preview))?;
            Self::set_first_post(state, post);
            this.replaced("posts");
        }
        Ok(())
    }

    /// `$this->posts[0]->post_date = $date` (L3531), on the object the posts hold and on every entry of
    /// `$unfiltered_posts` that is the same object.
    fn date_first_post(
        &self,
        state: &mut QueryState,
        run: &mut Execution,
        date: PhpValue,
    ) -> Result<(), QueryError> {
        let objects = &*self.ports.parser.objects;
        let first = Self::first_post(state)?;
        let mut dated = first.clone();
        objects.set_property(&mut dated, b"post_date", date)?;
        if let PhpValue::Array(items) = &mut run.unfiltered_posts {
            for (_, post) in items.iter_mut() {
                if identical(post, &first) {
                    *post = dated.clone();
                }
            }
        }
        Self::set_first_post(state, dated);
        Ok(())
    }
}

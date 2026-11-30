//! `parse_query()`'s front page, posts page and privacy page (class-wp-query.php L1081-L1131): a home query with
//! nothing but paging made the static front page; the `pagename` page as the queried object (or a post with the
//! same slug, under a `%postname%` structure); the posts page and the privacy page by that page or by `page_id`.
//! The options are compared loosely, as WordPress compares them (`'11' == 11`).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, key_to_string, loose_eq, to_php_int, unset};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use super::query::{no, on, vars, yes};
use super::vars::unset as unset_var;
use super::{QueryParserApi, QueryThis, across, hooked_call, option_hooks};
use crate::date::get_option;
use crate::php::patterns::POSTNAME_FIRST;
use crate::php::{identical, string, string_arg, truthy};

/// The keys a front page query may hold and stay the front page (L1092).
const FRONT_PAGE_KEYS: [&str; 4] = ["preview", "page", "paged", "cpage"];

impl QueryParserApi {
    /// `get_option( $name )`, a decision-4 boundary where its filters are hooked.
    pub(super) fn option(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        name: &str,
    ) -> Result<PhpValue, QueryError> {
        let hooks = option_hooks(name);
        let names: Vec<&str> = hooks.iter().map(String::as_str).collect();
        hooked_call(this, state, &*self.ports.hooks, &names, || {
            get_option(&*self.ports.options, name)
        })
    }

    /// Whether `show_on_front` is `'page'` (`'page' === get_option( 'show_on_front' )`).
    fn shows_page_on_front(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<bool, QueryError> {
        Ok(identical(
            &self.option(this, state, "show_on_front")?,
            &string("page"),
        ))
    }

    /// L1081-L1102: a home query on a site showing a page on the front, given nothing but `preview`, `page`, `paged`
    /// and `cpage` (an empty `pagename` and `embed` ignored), is that page; its `paged` is moved to `page`.
    pub(super) fn front_page(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        if !(on(&state.flags.is_home)
            && self.shows_page_on_front(this, state)?
            && truthy(&self.option(this, state, "page_on_front")?))
        {
            return Ok(());
        }
        let query = state.query.clone().unwrap_or(PhpValue::Null);
        let parsed = across(this, state, || self.ports.formatting.parse_args(&query))?;
        let PhpValue::Array(mut parsed) = parsed else {
            return Ok(());
        };
        // 'pagename' can be set and empty depending on matched rewrite rules. Ignore an empty 'pagename'.
        if speedyspec_php_serialize::semantics::get(&parsed, "pagename")
            .is_some_and(|v| identical(v, &string("")))
        {
            unset(&mut parsed, "pagename");
        }
        unset(&mut parsed, "embed");
        // `! array_diff( array_keys( $_query ), array( … ) )`: every key, as a string, one of the four.
        let only_paging = parsed
            .iter()
            .all(|(k, _)| FRONT_PAGE_KEYS.contains(&key_to_string(k).as_str()));
        if parsed.is_empty() || only_paging {
            state.flags.is_page = yes();
            state.flags.is_home = no();
            let page_on_front = self.option(this, state, "page_on_front")?;
            self.set_qv(state, "page_id", page_on_front)?;
            // Correct <!--nextpage--> for 'page_on_front'.
            if !self.qv_empty(state, "paged")? {
                let paged = self.qv(state, "paged")?;
                self.set_qv(state, "page", paged)?;
                unset_var(vars(state), &string("paged"))?;
            }
        }
        Ok(())
    }

    /// The posts page, when the page `id` is it on a site showing a page on the front (L1116-L1120 for the `pagename`
    /// page, L1128-L1132 for `page_id`); each caller checks the privacy page after it.
    fn posts_page(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
        id: &PhpValue,
    ) -> Result<(), QueryError> {
        if self.shows_page_on_front(this, state)?
            && loose_eq(&self.option(this, state, "page_for_posts")?, id)
        {
            state.flags.is_page = no();
            state.flags.is_home = yes();
            state.flags.is_posts_page = yes();
        }
        Ok(())
    }

    /// L1104-L1124: the `pagename` page as the queried object.
    pub(super) fn pagename_object(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let pagename = self.qv(state, "pagename")?;
        if identical(&pagename, &string("")) {
            return Ok(());
        }
        let mut object = across(this, state, || {
            self.ports.posts.page_by_path(&pagename, b"page")
        })?;
        state.queried_object = Some(object.clone());

        if truthy(&object)
            && identical(
                &self.object_property(&Some(object.clone()), b"post_type")?,
                &string("attachment"),
            )
        {
            let structure = self.option(this, state, "permalink_structure")?;
            let subject = string_arg(&*self.ports.strings, "preg_match", 2, "subject", &structure)?;
            if POSTNAME_FIRST.is_match(&subject)? {
                // See if we also have a post with the same slug.
                let post = across(this, state, || {
                    self.ports.posts.page_by_path(&pagename, b"post")
                })?;
                if truthy(&post) {
                    object = post;
                    state.queried_object = Some(object.clone());
                    state.flags.is_page = no();
                    state.flags.is_single = yes();
                }
            }
        }

        if !is_empty(&object) {
            let id = to_php_int(&self.object_property(&Some(object.clone()), b"ID")?);
            state.queried_object_id = Some(PhpValue::Int(id));
        } else {
            state.queried_object = None;
        }

        if let Some(id) = state
            .queried_object_id
            .clone()
            .filter(|v| !matches!(v, PhpValue::Null))
        {
            self.posts_page(this, state, &id)?;
            if loose_eq(
                &self.option(this, state, "wp_page_for_privacy_policy")?,
                &id,
            ) {
                state.flags.is_privacy_policy = yes();
            }
        }
        Ok(())
    }

    /// L1126-L1131: the posts page and the privacy page by `page_id`.
    pub(super) fn page_id_pages(
        &self,
        this: &dyn QueryThis,
        state: &mut QueryState,
    ) -> Result<(), QueryError> {
        let page_id = self.qv(state, "page_id")?;
        if !truthy(&page_id) {
            return Ok(());
        }
        self.posts_page(this, state, &page_id)?;
        if loose_eq(
            &self.option(this, state, "wp_page_for_privacy_policy")?,
            &page_id,
        ) {
            state.flags.is_privacy_policy = yes();
        }
        Ok(())
    }
}

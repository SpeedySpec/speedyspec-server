//! The properties a native maps between a `WP_Query` object and the Rust state (a field-masked Data Mapper).
//!
//! The phase-2 and phase-3 natives map every property: their bodies read most of them. The loop, postdata and
//! conditional natives map only the properties their bodies read and write, as the rules list them beside each
//! `*_with` body ([`speedyspec_wp_query::fields`]): the rest of [`QueryState`] stays at its default (unset to the
//! rules) and is never written back, so what a hook given `$this` changes outside the mask stays on the object. A
//! debug assertion checks that the rules left every property outside the mask as they found it.

use speedyspec_wp_query::fields;
use speedyspec_wp_query_contracts::QueryState;

/// The `WP_Query` properties one native maps, by name.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FieldMask(pub(crate) &'static [&'static str]);

impl FieldMask {
    /// The mask of the conditional `name`, or `None` for a name no conditional has.
    pub(crate) fn conditional(name: &str) -> Option<FieldMask> {
        fields::conditional_fields(name).map(FieldMask)
    }
}

pub(crate) const NEXT_POST: FieldMask = FieldMask(fields::NEXT_POST_FIELDS);
pub(crate) const THE_POST: FieldMask = FieldMask(fields::THE_POST_FIELDS);
pub(crate) const HAVE_POSTS: FieldMask = FieldMask(fields::HAVE_POSTS_FIELDS);
pub(crate) const REWIND_POSTS: FieldMask = FieldMask(fields::REWIND_POSTS_FIELDS);
pub(crate) const NEXT_COMMENT: FieldMask = FieldMask(fields::NEXT_COMMENT_FIELDS);
pub(crate) const THE_COMMENT: FieldMask = FieldMask(fields::THE_COMMENT_FIELDS);
pub(crate) const HAVE_COMMENTS: FieldMask = FieldMask(fields::HAVE_COMMENTS_FIELDS);
pub(crate) const REWIND_COMMENTS: FieldMask = FieldMask(fields::REWIND_COMMENTS_FIELDS);
pub(crate) const SETUP_POSTDATA: FieldMask = FieldMask(fields::SETUP_POSTDATA_FIELDS);
pub(crate) const GENERATE_POSTDATA: FieldMask = FieldMask(fields::GENERATE_POSTDATA_FIELDS);
pub(crate) const RESET_POSTDATA: FieldMask = FieldMask(fields::RESET_POSTDATA_FIELDS);
/// `__get()` and `__isset()`: the list they check, and the two properties it names.
pub(crate) const MAGIC: FieldMask =
    FieldMask(&["compat_fields", "query_vars_hash", "query_vars_changed"]);

/// Whether the rules left every property `mask` does not map as the state held it (each unset, as it was read).
/// A typed flag (`is_sitemap`, `is_random`) is compared too.
pub(crate) fn untouched_outside(mask: &FieldMask, before: &QueryState, after: &QueryState) -> bool {
    let mut b = before.clone();
    let mut a = after.clone();
    for name in mask.0 {
        clear(&mut b, name);
        clear(&mut a, name);
    }
    a == b
}

/// Sets the property `name` of `state` to its default, so two states can be compared outside a mask.
fn clear(state: &mut QueryState, name: &str) {
    let f = &mut state.flags;
    let slot = match name {
        "query" => &mut state.query,
        "query_vars" => &mut state.query_vars,
        "tax_query" => &mut state.tax_query,
        "meta_query" => &mut state.meta_query,
        "date_query" => &mut state.date_query,
        "queried_object" => &mut state.queried_object,
        "queried_object_id" => &mut state.queried_object_id,
        "request" => &mut state.request,
        "posts" => &mut state.posts,
        "post_count" => &mut state.post_count,
        "current_post" => &mut state.current_post,
        "before_loop" => &mut state.before_loop,
        "in_the_loop" => &mut state.in_the_loop,
        "post" => &mut state.post,
        "comments" => &mut state.comments,
        "comment_count" => &mut state.comment_count,
        "current_comment" => &mut state.current_comment,
        "comment" => &mut state.comment,
        "found_posts" => &mut state.found_posts,
        "max_num_pages" => &mut state.max_num_pages,
        "max_num_comment_pages" => &mut state.max_num_comment_pages,
        "is_single" => &mut f.is_single,
        "is_preview" => &mut f.is_preview,
        "is_page" => &mut f.is_page,
        "is_archive" => &mut f.is_archive,
        "is_date" => &mut f.is_date,
        "is_year" => &mut f.is_year,
        "is_month" => &mut f.is_month,
        "is_day" => &mut f.is_day,
        "is_time" => &mut f.is_time,
        "is_author" => &mut f.is_author,
        "is_category" => &mut f.is_category,
        "is_tag" => &mut f.is_tag,
        "is_tax" => &mut f.is_tax,
        "is_search" => &mut f.is_search,
        "is_feed" => &mut f.is_feed,
        "is_comment_feed" => &mut f.is_comment_feed,
        "is_trackback" => &mut f.is_trackback,
        "is_home" => &mut f.is_home,
        "is_privacy_policy" => &mut f.is_privacy_policy,
        "is_404" => &mut f.is_404,
        "is_embed" => &mut f.is_embed,
        "is_paged" => &mut f.is_paged,
        "is_admin" => &mut f.is_admin,
        "is_attachment" => &mut f.is_attachment,
        "is_singular" => &mut f.is_singular,
        "is_robots" => &mut f.is_robots,
        "is_favicon" => &mut f.is_favicon,
        "is_posts_page" => &mut f.is_posts_page,
        "is_post_type_archive" => &mut f.is_post_type_archive,
        "thumbnails_cached" => &mut state.thumbnails_cached,
        "query_vars_hash" => &mut state.query_vars_hash,
        "query_vars_changed" => &mut state.query_vars_changed,
        "allow_query_attachment_by_filename" => &mut state.allow_query_attachment_by_filename,
        "stopwords" => &mut state.stopwords,
        "compat_fields" => &mut state.compat_fields,
        "compat_methods" => &mut state.compat_methods,
        "query_cache_key" => &mut state.query_cache_key,
        "is_sitemap" => {
            f.is_sitemap = None;
            return;
        }
        "is_random" => {
            f.is_random = None;
            return;
        }
        _ => return,
    };
    *slot = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_php_serialize::PhpValue;

    #[test]
    fn outside_the_mask_is_compared() {
        let before = QueryState::default();
        let mut inside = before.clone();
        inside.current_post = Some(PhpValue::Int(0));
        assert!(untouched_outside(&HAVE_POSTS, &before, &inside));
        let mut outside = before.clone();
        outside.request = Some(PhpValue::Str(b"x".to_vec()));
        assert!(!untouched_outside(&HAVE_POSTS, &before, &outside));
        let mut typed = before.clone();
        typed.flags.is_random = Some(true);
        assert!(!untouched_outside(&HAVE_POSTS, &before, &typed));
        assert!(untouched_outside(
            &FieldMask::conditional("is_random").unwrap(),
            &before,
            &typed
        ));
    }
}

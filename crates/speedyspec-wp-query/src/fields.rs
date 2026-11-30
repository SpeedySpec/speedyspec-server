//! The `WP_Query` properties each loop, postdata and conditional body reads or writes, by name, for a binding that
//! maps only those (a field-masked Data Mapper).
//!
//! Each list is the closure of the body over every `$this->` step WordPress takes from it when every step is
//! WordPress's own (the exact class): a body that calls `$this->get_queried_object()` lists what that reads too, and
//! one that fires a hook given `$this` lists what the rest of the body reads after it. A step a subclass overrides
//! runs in PHP on the object, so what it reads beyond the list is read there, from the object itself. A property
//! outside a body's list is one the body neither reads nor writes: a binding may leave it out of the state (unset to
//! the rules) and must never write it back.
//!
//! Each list sits beside its `*_with` body in the docs, and both are pinned by the PHP binding's tests: a body that
//! reads outside its list answers differently from stock WordPress there, and one that writes outside it fails the
//! binding's debug assertion.

/// `get_queried_object()` and `get_queried_object_id()` (L4021, L4119): the vars it asks `$this->get()` for, the tax
/// query's `queried_terms`, the post, and the flags it branches on, with the two properties it writes.
pub const QUERIED_OBJECT_FIELDS: &[&str] = &[
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
];

/// `next_post()` (L3774).
pub const NEXT_POST_FIELDS: &[&str] = &["current_post", "posts", "post"];

/// `rewind_posts()` (L3908).
pub const REWIND_POSTS_FIELDS: &[&str] = &["current_post", "post_count", "posts", "post"];

/// `have_posts()` (L3871): the cursor, the count, `before_loop` and `in_the_loop`, and `$this->rewind_posts()`'s.
pub const HAVE_POSTS_FIELDS: &[&str] = &[
    "current_post",
    "post_count",
    "posts",
    "post",
    "in_the_loop",
    "before_loop",
];

/// `generate_postdata()` (L4949): `$this->get( 'page' )`, `$this->is_page()`, `$this->is_single()`,
/// `$this->is_feed()`, and the global `get_queried_object_id()` where `$wp_query` is this query.
pub const GENERATE_POSTDATA_FIELDS: &[&str] = &[
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
    "is_page",
    "is_single",
    "is_feed",
];

/// `setup_postdata()` (L4901): `$this->generate_postdata()`'s.
pub const SETUP_POSTDATA_FIELDS: &[&str] = GENERATE_POSTDATA_FIELDS;

/// `reset_postdata()` (L5155): `$this->post`, then `$this->setup_postdata()`'s.
pub const RESET_POSTDATA_FIELDS: &[&str] = GENERATE_POSTDATA_FIELDS;

/// `the_post()` (L3793): the loop's, `fields` and the cache flags among the vars, then `$this->next_post()`'s and
/// `$this->setup_postdata()`'s.
pub const THE_POST_FIELDS: &[&str] = &[
    "current_post",
    "post_count",
    "posts",
    "post",
    "in_the_loop",
    "before_loop",
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
    "is_page",
    "is_single",
    "is_feed",
];

/// `next_comment()` (L3922) and `the_comment()` (L3937).
pub const NEXT_COMMENT_FIELDS: &[&str] = &["current_comment", "comments", "comment"];

/// `the_comment()` (L3937): `$this->next_comment()`'s.
pub const THE_COMMENT_FIELDS: &[&str] = NEXT_COMMENT_FIELDS;

/// `rewind_comments()` (L3978).
pub const REWIND_COMMENTS_FIELDS: &[&str] =
    &["current_comment", "comment_count", "comments", "comment"];

/// `have_comments()` (L3963): `$this->rewind_comments()`'s.
pub const HAVE_COMMENTS_FIELDS: &[&str] = REWIND_COMMENTS_FIELDS;

/// `is_post_type_archive()` (L4217): the flag and the `post_type` var.
pub const IS_POST_TYPE_ARCHIVE_FIELDS: &[&str] = &["is_post_type_archive", "query_vars"];

/// `is_feed()` (L4486): the flag and the `feed` var.
pub const IS_FEED_FIELDS: &[&str] = &["is_feed", "query_vars"];

/// `is_author()`, `is_category()`, `is_tag()`, `is_tax()` and `is_singular()` (L4282-L4810): the flag (each is among
/// them) and `$this->get_queried_object()`'s.
pub const IS_QUERIED_FIELDS: &[&str] = QUERIED_OBJECT_FIELDS;

/// `is_attachment()` (L4245): the flag and `$this->get_queried_object()`'s.
pub const IS_ATTACHMENT_FIELDS: &[&str] = &[
    "is_attachment",
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
];

/// `is_page()` (L4606) and `is_privacy_policy()` (L4566, through `$this->is_page()`): the flag and
/// `$this->get_queried_object()`'s.
pub const IS_PAGE_FIELDS: &[&str] = &[
    "is_page",
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
];

/// `is_single()` (L4740): the flag and `$this->get_queried_object()`'s.
pub const IS_SINGLE_FIELDS: &[&str] = &[
    "is_single",
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
];

/// `is_front_page()` (L4523): `$this->is_home()` and `$this->is_page()`'s.
pub const IS_FRONT_PAGE_FIELDS: &[&str] = &[
    "is_home",
    "is_page",
    "query_vars",
    "tax_query",
    "queried_object",
    "queried_object_id",
    "post",
    "is_category",
    "is_tag",
    "is_tax",
    "is_post_type_archive",
    "is_posts_page",
    "is_singular",
    "is_author",
];

/// `is_comments_popup()` (L4459): it reads nothing of the query.
pub const IS_COMMENTS_POPUP_FIELDS: &[&str] = &[];

/// The fields the conditional `name` reads (one of the 13 that take arguments or read options, or one of the 18
/// that read a flag, whose list is that flag), or `None` for a name that is neither.
pub fn conditional_fields(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "is_post_type_archive" => IS_POST_TYPE_ARCHIVE_FIELDS,
        "is_attachment" => IS_ATTACHMENT_FIELDS,
        "is_author" | "is_category" | "is_tag" | "is_tax" | "is_singular" => IS_QUERIED_FIELDS,
        "is_feed" => IS_FEED_FIELDS,
        "is_front_page" => IS_FRONT_PAGE_FIELDS,
        "is_privacy_policy" | "is_page" => IS_PAGE_FIELDS,
        "is_single" => IS_SINGLE_FIELDS,
        "is_comments_popup" => IS_COMMENTS_POPUP_FIELDS,
        "is_archive" => &["is_archive"],
        "is_date" => &["is_date"],
        "is_day" => &["is_day"],
        "is_comment_feed" => &["is_comment_feed"],
        "is_home" => &["is_home"],
        "is_month" => &["is_month"],
        "is_paged" => &["is_paged"],
        "is_preview" => &["is_preview"],
        "is_robots" => &["is_robots"],
        "is_favicon" => &["is_favicon"],
        "is_search" => &["is_search"],
        "is_time" => &["is_time"],
        "is_trackback" => &["is_trackback"],
        "is_year" => &["is_year"],
        "is_404" => &["is_404"],
        "is_embed" => &["is_embed"],
        "is_sitemap" => &["is_sitemap"],
        "is_random" => &["is_random"],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each list that is another's closure holds it.
    #[test]
    fn closures_hold_their_steps() {
        let holds = |outer: &[&str], inner: &[&str]| inner.iter().all(|f| outer.contains(f));
        assert!(holds(GENERATE_POSTDATA_FIELDS, QUERIED_OBJECT_FIELDS));
        assert!(holds(THE_POST_FIELDS, HAVE_POSTS_FIELDS));
        assert!(holds(THE_POST_FIELDS, NEXT_POST_FIELDS));
        assert!(holds(THE_POST_FIELDS, SETUP_POSTDATA_FIELDS));
        assert!(holds(HAVE_POSTS_FIELDS, REWIND_POSTS_FIELDS));
        assert!(holds(HAVE_COMMENTS_FIELDS, REWIND_COMMENTS_FIELDS));
        for name in [IS_PAGE_FIELDS, IS_SINGLE_FIELDS, IS_ATTACHMENT_FIELDS] {
            assert!(holds(name, QUERIED_OBJECT_FIELDS));
        }
        assert!(holds(IS_FRONT_PAGE_FIELDS, IS_PAGE_FIELDS));
        for name in [
            "is_author",
            "is_category",
            "is_tag",
            "is_tax",
            "is_singular",
        ] {
            assert!(IS_QUERIED_FIELDS.contains(&name));
        }
    }
}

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
//! Each list is declared beside the `*_with` body it serves, in the body's own module, whose docs link it; this module
//! gathers them. Both are pinned by the PHP binding's tests: a body that reads outside its list answers differently
//! from stock WordPress there, and one that writes outside it fails the binding's debug assertion.

pub use crate::conditionals::{
    IS_ATTACHMENT_FIELDS, IS_COMMENTS_POPUP_FIELDS, IS_FEED_FIELDS, IS_FRONT_PAGE_FIELDS,
    IS_PAGE_FIELDS, IS_POST_TYPE_ARCHIVE_FIELDS, IS_QUERIED_FIELDS, IS_SINGLE_FIELDS,
    conditional_fields,
};
pub use crate::cursor::{
    GENERATE_POSTDATA_FIELDS, HAVE_COMMENTS_FIELDS, HAVE_POSTS_FIELDS, NEXT_COMMENT_FIELDS,
    NEXT_POST_FIELDS, RESET_POSTDATA_FIELDS, REWIND_COMMENTS_FIELDS, REWIND_POSTS_FIELDS,
    SETUP_POSTDATA_FIELDS, THE_COMMENT_FIELDS, THE_POST_FIELDS,
};
pub use crate::parse::QUERIED_OBJECT_FIELDS;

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

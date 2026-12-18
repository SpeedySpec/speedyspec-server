//! The rule of post.php's `wp_check_for_changed_slugs()` and `wp_check_for_changed_dates()` (7.2-RC2 L7809-L7890),
//! the `post_updated` callbacks that keep `_wp_old_slug` and `_wp_old_date`: what to add and what to delete, given
//! the post's new and previous value and the values already kept. The adapter reads the post and writes the meta.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;

/// One change to the kept old values.
#[derive(Debug, Clone, PartialEq)]
pub enum OldValueChange {
    /// `add_post_meta( $post_id, $key, $value )`.
    Add(PhpValue),
    /// `delete_post_meta( $post_id, $key, $value )`.
    Delete(PhpValue),
}

/// What the callbacks read of the post after the update.
#[derive(Debug, Clone)]
pub struct UpdatedPost<'a> {
    /// `$post->post_status`, as stored on the object.
    pub status: &'a PhpValue,
    /// `$post->post_type`, as stored on the object.
    pub post_type: &'a PhpValue,
}

/// The shared rule: nothing when `new === previous`; nothing unless the post is published (or an inherited
/// attachment) and its type is not hierarchical (`hierarchical` is asked only then, as PHP's `||` asks it); else
/// the previous value is kept when it is not empty and not kept yet, and the new value is dropped when it was kept.
/// `kept` is `(array) get_post_meta( $post_id, $key )`, read only past those checks, as WordPress reads it, and
/// compared strictly (`in_array( …, true )`).
pub fn old_value_changes<E>(
    new: &PhpValue,
    previous: &PhpValue,
    post: &UpdatedPost<'_>,
    hierarchical: impl FnOnce() -> Result<bool, E>,
    kept: impl FnOnce() -> Result<Vec<PhpValue>, E>,
) -> Result<Vec<OldValueChange>, E> {
    if new == previous {
        return Ok(Vec::new());
    }
    let is =
        |value: &PhpValue, text: &[u8]| matches!(value, PhpValue::Str(s) if s.as_slice() == text);
    let published = is(post.status, b"publish")
        || (is(post.post_type, b"attachment") && is(post.status, b"inherit"));
    if !published || hierarchical()? {
        return Ok(Vec::new());
    }
    let kept = kept()?;
    let mut changes = Vec::new();
    if !is_empty(previous) && !kept.contains(previous) {
        changes.push(OldValueChange::Add(previous.clone()));
    }
    if kept.contains(new) {
        changes.push(OldValueChange::Delete(new.clone()));
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> PhpValue {
        PhpValue::Str(v.as_bytes().to_vec())
    }

    fn changes(
        new: &str,
        previous: &str,
        status: &str,
        post_type: &str,
        kept: &[PhpValue],
    ) -> Vec<OldValueChange> {
        let (status, post_type) = (s(status), s(post_type));
        let post = UpdatedPost {
            status: &status,
            post_type: &post_type,
        };
        old_value_changes::<()>(
            &s(new),
            &s(previous),
            &post,
            || Ok(false),
            || Ok(kept.to_vec()),
        )
        .unwrap()
    }

    #[test]
    fn changed_slugs_records_old_slug() {
        assert_eq!(
            changes("b", "a", "publish", "post", &[]),
            vec![OldValueChange::Add(s("a"))]
        );
    }

    #[test]
    fn renaming_back_deletes_the_kept_slug() {
        assert_eq!(
            changes("a", "b", "publish", "post", &[s("a")]),
            vec![OldValueChange::Add(s("b")), OldValueChange::Delete(s("a"))]
        );
    }

    #[test]
    fn unchanged_drafts_and_hierarchical_types_change_nothing() {
        assert!(changes("a", "a", "publish", "post", &[]).is_empty());
        assert!(changes("b", "a", "draft", "post", &[]).is_empty());
        let (status, post_type) = (s("publish"), s("page"));
        let post = UpdatedPost {
            status: &status,
            post_type: &post_type,
        };
        let read = std::cell::Cell::new(false);
        let found = old_value_changes::<()>(
            &s("b"),
            &s("a"),
            &post,
            || Ok(true),
            || {
                read.set(true);
                Ok(Vec::new())
            },
        );
        assert!(found.unwrap().is_empty());
        assert!(
            !read.get(),
            "the kept values are not read for a hierarchical type"
        );
    }

    #[test]
    fn an_inherited_attachment_counts_as_published() {
        assert_eq!(
            changes("b", "a", "inherit", "attachment", &[]),
            vec![OldValueChange::Add(s("a"))]
        );
        assert!(changes("b", "a", "inherit", "post", &[]).is_empty());
    }

    #[test]
    fn an_empty_previous_value_is_not_kept_and_kept_values_compare_strictly() {
        assert!(changes("b", "", "publish", "post", &[]).is_empty());
        assert!(changes("b", "0", "publish", "post", &[]).is_empty());
        assert_eq!(
            changes("1", "a", "publish", "post", &[PhpValue::Int(1), s("a")]),
            Vec::<OldValueChange>::new()
        );
    }

    #[test]
    fn changed_dates_records_old_date() {
        assert_eq!(
            changes("2026-12-14", "2026-12-13", "publish", "post", &[]),
            vec![OldValueChange::Add(s("2026-12-13"))]
        );
    }
}

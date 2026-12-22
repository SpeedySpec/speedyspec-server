//! `MemoryPostCommentStatuses` (Repository): the comment statuses a post's trash keeps, held in memory.

use std::cell::RefCell;

use speedyspec_wp_posts_contracts::{PostCommentStatuses, PostError, PostId};

/// `$wpdb->comments`' `comment_ID`, `comment_post_ID` and `comment_approved`, in insertion order (the engine's order
/// for a table with no `ORDER BY`).
#[derive(Default)]
pub struct MemoryPostCommentStatuses {
    rows: RefCell<Vec<(i64, PostId, Vec<u8>)>>,
}

impl MemoryPostCommentStatuses {
    pub fn new() -> MemoryPostCommentStatuses {
        MemoryPostCommentStatuses::default()
    }

    /// A comment on `post` with `status`.
    pub fn seed(&self, comment: i64, post: PostId, status: &str) {
        self.rows
            .borrow_mut()
            .push((comment, post, status.as_bytes().to_vec()));
    }

    /// A comment's `comment_approved`; `None` for no such comment.
    pub fn status_of(&self, comment: i64) -> Option<Vec<u8>> {
        self.rows
            .borrow()
            .iter()
            .find(|(id, _, _)| *id == comment)
            .map(|(_, _, status)| status.clone())
    }
}

impl PostCommentStatuses for MemoryPostCommentStatuses {
    fn statuses(&self, post: PostId) -> Result<Vec<(Vec<u8>, Vec<u8>)>, PostError> {
        Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|(_, of, _)| *of == post)
            .map(|(id, _, status)| (id.to_string().into_bytes(), status.clone()))
            .collect())
    }

    /// MySQL counts only the rows whose value changes.
    fn trash(&self, post: PostId) -> Result<Option<u64>, PostError> {
        let mut changed = 0;
        for (_, of, status) in self.rows.borrow_mut().iter_mut() {
            if *of == post && status.as_slice() != b"post-trashed" {
                *status = b"post-trashed".to_vec();
                changed += 1;
            }
        }
        Ok(Some(changed))
    }

    fn restore(&self, status: &[u8], ids: &[i64]) -> Result<(), PostError> {
        for (id, _, held) in self.rows.borrow_mut().iter_mut() {
            if ids.contains(id) {
                *held = status.to_vec();
            }
        }
        Ok(())
    }
}

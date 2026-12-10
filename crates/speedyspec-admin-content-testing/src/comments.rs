//! The comments area's fakes: comments by id (each read counted), the counts, the comment writes (each call recorded
//! and written to the journal) and the template functions over the same comments.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{get, to_php_int, to_php_string};
use speedyspec_wp_comments_contracts::{
    Comment, CommentCounts, CommentError, CommentStatus, CommentTemplates, CommentWriteError,
    CommentWrites, Comments, SetStatus,
};

use crate::Journal;

/// A comment on `post_id` with `approved` (`"1"`, `"0"`, `"spam"`, `"trash"`), by "Ann" of `https://ann.test`.
pub fn comment(id: u64, post_id: u64, approved: &str) -> Comment {
    Comment {
        id,
        post_id,
        author: "Ann &amp; Co".to_owned(),
        author_email: "ann@example.test".to_owned(),
        author_url: "https://ann.test".to_owned(),
        author_ip: "127.0.0.1".to_owned(),
        date: "2026-12-01 10:20:30".to_owned(),
        date_gmt: "2026-12-01 10:20:30".to_owned(),
        content: format!("Comment {id}"),
        karma: 0,
        approved: approved.to_owned(),
        agent: String::new(),
        comment_type: "comment".to_owned(),
        parent: 0,
        user_id: 0,
    }
}

/// Comments by id; every `get` counted. A read fails while `fail` is set.
#[derive(Default)]
pub struct FakeComments {
    pub comments: RefCell<BTreeMap<u64, Comment>>,
    pub gets: Cell<usize>,
    /// What `wp_count_comments()` answers.
    pub counts: RefCell<CommentCounts>,
    /// Every `count` query, and what it answers.
    pub count_queries: RefCell<Vec<PhpValue>>,
    pub count_answer: Cell<u64>,
    /// Every `ids_to_empty` call: the status and the time.
    pub to_empty: RefCell<Vec<(String, String)>>,
    /// What `ids_to_empty` answers: the comments older than the time given.
    pub empty_ids: RefCell<Vec<u64>>,
    /// Every `ids` query.
    pub id_queries: RefCell<Vec<PhpValue>>,
    pub fail: Cell<bool>,
}

impl FakeComments {
    /// Adds `comment` under its own id.
    pub fn insert(&self, comment: Comment) {
        self.comments.borrow_mut().insert(comment.id, comment);
    }

    fn failing(&self) -> Result<(), CommentError> {
        if self.fail.get() {
            Err(CommentError::Database("down".to_owned()))
        } else {
            Ok(())
        }
    }
}

impl Comments for FakeComments {
    fn get(&self, id: u64) -> Result<Option<Comment>, CommentError> {
        self.gets.set(self.gets.get() + 1);
        self.failing()?;
        Ok(self.comments.borrow().get(&id).cloned())
    }
    fn status(&self, id: u64) -> Result<Option<CommentStatus>, CommentError> {
        self.failing()?;
        Ok(self
            .comments
            .borrow()
            .get(&id)
            .and_then(|c| match c.approved.as_str() {
                "1" => Some(CommentStatus::Approved),
                "0" => Some(CommentStatus::Unapproved),
                "spam" => Some(CommentStatus::Spam),
                "trash" => Some(CommentStatus::Trash),
                _ => None,
            }))
    }
    fn counts(&self, _: Option<u64>) -> Result<CommentCounts, CommentError> {
        self.failing()?;
        Ok(self.counts.borrow().clone())
    }
    /// The ids of the comments whose parent is in the query's `parent__in`, when it has one; else every id. With
    /// `status` `approve`, only the approved; with `offset` and `number`, that page of them, in id order.
    fn ids(&self, query: PhpValue) -> Result<Vec<u64>, CommentError> {
        self.failing()?;
        let arg = |name: &str| match &query {
            PhpValue::Array(items) => get(items, name).cloned(),
            _ => None,
        };
        let parents: Option<Vec<i64>> = arg("parent__in").map(|parents| match parents {
            PhpValue::Array(ids) => ids.iter().map(|(_, id)| to_php_int(id)).collect(),
            other => vec![to_php_int(&other)],
        });
        let approved_only = arg("status").is_some_and(|s| to_php_string(&s) == b"approve");
        let offset = arg("offset").map_or(0, |o| usize::try_from(to_php_int(&o)).unwrap_or(0));
        let number = arg("number").map(|n| usize::try_from(to_php_int(&n)).unwrap_or(0));
        self.id_queries.borrow_mut().push(query);
        Ok(self
            .comments
            .borrow()
            .values()
            .filter(|c| {
                parents
                    .as_ref()
                    .is_none_or(|parents| parents.contains(&(c.parent as i64)))
                    && (!approved_only || c.approved == "1")
            })
            .map(|c| c.id)
            .skip(offset)
            .take(number.unwrap_or(usize::MAX))
            .collect())
    }
    fn count(&self, query: PhpValue) -> Result<u64, CommentError> {
        self.failing()?;
        self.count_queries.borrow_mut().push(query);
        Ok(self.count_answer.get())
    }
    fn ids_to_empty(&self, status: &str, before_gmt: &str) -> Result<Vec<u64>, CommentError> {
        self.failing()?;
        self.to_empty
            .borrow_mut()
            .push((status.to_owned(), before_gmt.to_owned()));
        Ok(self.empty_ids.borrow().clone())
    }
}

/// One comment write, as recorded.
#[derive(Clone, Debug, PartialEq)]
pub enum CommentWriteCall {
    SetStatus(u64, SetStatus),
    Trash(u64),
    Untrash(u64),
    Spam(u64),
    Unspam(u64),
    Delete(u64, bool),
    Update(PhpValue),
    InsertNew(PhpValue),
    DeferCounting(bool),
}

/// The comment writes: each recorded and written to the journal (`comment_writes:{call}`). Each succeeds (the insert
/// answering `new_id`) and changes the comment in `comments`, when set, as WordPress would: `wp_set_comment_status()`
/// stores `"1"` (approve), `"0"` (hold), `"spam"` or `"trash"` and nothing else; `wp_trash_comment()` and
/// `wp_spam_comment()` store their own and keep the status they replace as `_wp_trash_meta_status`
/// ([`Self::trash_meta`]); untrash and unspam restore that status and drop it, `"0"` when none was kept; delete
/// without `force` trashes a comment not in the Trash or spam (as `wp_trash_comment()`) and removes the rest. A status
/// write to the status the comment already has updates no row, so it answers `false` and changes nothing, the meta
/// included (`wp_set_comment_status()`'s `$wpdb->update` of no row). While `refuse` is set every write, recorded
/// first, answers its error; while `falsy` is set the status writes and delete answer `false` and change nothing.
/// `update` answers 1, or 0 while `unchanged` is set; it changes no comment. `insert_new` answers `new_id` and, when it
/// is not 0 and `detached` is not set, stores the new comment under it (approved, from the data's fields, unslashed).
#[derive(Default)]
pub struct FakeCommentWrites {
    pub calls: RefCell<Vec<CommentWriteCall>>,
    pub new_id: Cell<u64>,
    pub journal: Journal,
    /// The comments the writes change; `None` leaves every comment as it is.
    pub comments: Option<Rc<FakeComments>>,
    /// A falsy `wp_set_comment_status()`, `wp_trash_comment()`, ...: `false`, nothing changed.
    pub falsy: Cell<bool>,
    /// The error every write answers.
    pub refuse: RefCell<Option<CommentWriteError>>,
    /// `wp_update_comment()` updated no row: `update` answers 0.
    pub unchanged: Cell<bool>,
    /// `_wp_trash_meta_status` by comment: the status a trash or spam replaced, which untrash and unspam restore.
    pub trash_meta: RefCell<BTreeMap<u64, String>>,
    /// `wp_new_comment()` answers `new_id` but stores nothing, so `get_comment()` cannot find it.
    pub detached: Cell<bool>,
    /// The comments whose writes fail (the database down), each recorded first: one comment of a batch failing.
    pub failing_ids: RefCell<Vec<u64>>,
}

/// `wp_unslash()` of one field: each backslash drops and keeps the byte it escapes.
fn unslash(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut escaped = false;
    for &b in bytes {
        if escaped {
            out.push(if b == b'0' { 0 } else { b });
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else {
            out.push(b);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The comment `wp_new_comment( $data )` stores under `id`: approved, from the data's fields.
fn new_comment(id: u64, data: &PhpValue) -> Comment {
    let items = match data {
        PhpValue::Array(items) => items.as_slice(),
        _ => &[],
    };
    let text =
        |name: &str| get(items, name).map_or_else(String::new, |v| unslash(&to_php_string(v)));
    let int = |name: &str| get(items, name).map_or(0, |v| to_php_int(v).max(0) as u64);
    Comment {
        id,
        post_id: int("comment_post_ID"),
        author: text("comment_author"),
        author_email: text("comment_author_email"),
        author_url: text("comment_author_url"),
        author_ip: String::new(),
        date: "2026-12-10 09:00:00".to_owned(),
        date_gmt: "2026-12-10 09:00:00".to_owned(),
        content: text("comment_content"),
        karma: 0,
        approved: "1".to_owned(),
        agent: String::new(),
        comment_type: text("comment_type"),
        parent: int("comment_parent"),
        user_id: int("user_id"),
    }
}

impl FakeCommentWrites {
    fn record(&self, call: CommentWriteCall) {
        self.journal
            .borrow_mut()
            .push(format!("comment_writes:{call:?}"));
        self.calls.borrow_mut().push(call);
    }

    /// A write recorded, then its error while `refuse` is set, or a database failure for one of `failing_ids`.
    fn write(&self, call: CommentWriteCall) -> Result<(), CommentWriteError> {
        let id = match &call {
            CommentWriteCall::SetStatus(id, _)
            | CommentWriteCall::Trash(id)
            | CommentWriteCall::Untrash(id)
            | CommentWriteCall::Spam(id)
            | CommentWriteCall::Unspam(id)
            | CommentWriteCall::Delete(id, _) => Some(*id),
            _ => None,
        };
        self.record(call);
        if id.is_some_and(|id| self.failing_ids.borrow().contains(&id)) {
            return Err(CommentWriteError::Failed(CommentError::Database(
                "down".to_owned(),
            )));
        }
        match self.refuse.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// `wp_set_comment_status()` of comment `id` to `approved`: recorded, then refused, falsy, or stored.
    fn status_write(
        &self,
        call: CommentWriteCall,
        id: u64,
        approved: &str,
    ) -> Result<bool, CommentWriteError> {
        self.status_write_with(call, id, |_| approved.to_owned(), |_| {})
    }

    /// A status write of comment `id` to the status `next` gives from the current one. The same status updates no
    /// row: `false`, nothing changed. Else it is stored and `changed` runs with the status it replaced.
    fn status_write_with(
        &self,
        call: CommentWriteCall,
        id: u64,
        next: impl FnOnce(&str) -> String,
        changed: impl FnOnce(&str),
    ) -> Result<bool, CommentWriteError> {
        self.write(call)?;
        if self.falsy.get() {
            return Ok(false);
        }
        if let Some(comments) = &self.comments
            && let Some(comment) = comments.comments.borrow_mut().get_mut(&id)
        {
            let to = next(&comment.approved);
            if to == comment.approved {
                return Ok(false);
            }
            let before = std::mem::replace(&mut comment.approved, to);
            changed(&before);
        }
        Ok(true)
    }

    /// `wp_trash_comment()` / `wp_spam_comment()`: `to` stored and the status it replaces kept as
    /// `_wp_trash_meta_status`, only when the status write changed it.
    fn set_aside(
        &self,
        call: CommentWriteCall,
        id: u64,
        to: &str,
    ) -> Result<bool, CommentWriteError> {
        self.status_write_with(
            call,
            id,
            |_| to.to_owned(),
            |before| {
                self.trash_meta.borrow_mut().insert(id, before.to_owned());
            },
        )
    }

    /// `wp_untrash_comment()` / `wp_unspam_comment()`: `_wp_trash_meta_status` restored (`"0"` when empty), and
    /// dropped only when the status write changed the comment.
    fn restore(&self, call: CommentWriteCall, id: u64) -> Result<bool, CommentWriteError> {
        let kept = self
            .trash_meta
            .borrow()
            .get(&id)
            .filter(|status| !status.is_empty())
            .cloned()
            .unwrap_or_else(|| "0".to_owned());
        self.status_write_with(
            call,
            id,
            |_| kept,
            |_| {
                self.trash_meta.borrow_mut().remove(&id);
            },
        )
    }
}

impl CommentWrites for FakeCommentWrites {
    fn set_status(&self, id: u64, status: SetStatus, _: bool) -> Result<bool, CommentWriteError> {
        let call = CommentWriteCall::SetStatus(id, status);
        match status {
            SetStatus::Approve => self.status_write(call, id, "1"),
            SetStatus::Hold => self.status_write(call, id, "0"),
            // `wp_set_comment_status()` writes no meta; `wp_spam_comment()` and `wp_trash_comment()` do.
            SetStatus::Spam => self.status_write(call, id, "spam"),
            SetStatus::Trash => self.status_write(call, id, "trash"),
        }
    }
    fn trash(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.set_aside(CommentWriteCall::Trash(id), id, "trash")
    }
    fn untrash(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.restore(CommentWriteCall::Untrash(id), id)
    }
    fn spam(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.set_aside(CommentWriteCall::Spam(id), id, "spam")
    }
    fn unspam(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.restore(CommentWriteCall::Unspam(id), id)
    }
    fn delete(&self, id: u64, force: bool) -> Result<bool, CommentWriteError> {
        let trashes = !force
            && self.comments.as_ref().is_some_and(|comments| {
                comments
                    .comments
                    .borrow()
                    .get(&id)
                    .is_some_and(|c| !matches!(c.approved.as_str(), "trash" | "spam"))
            });
        if trashes {
            // `wp_delete_comment()` hands a comment not yet in the Trash or spam to `wp_trash_comment()`.
            return self.set_aside(CommentWriteCall::Delete(id, force), id, "trash");
        }
        self.write(CommentWriteCall::Delete(id, force))?;
        if self.falsy.get() {
            return Ok(false);
        }
        if let Some(comments) = &self.comments {
            comments.comments.borrow_mut().remove(&id);
            self.trash_meta.borrow_mut().remove(&id);
        }
        Ok(true)
    }
    fn update(&self, data: PhpValue) -> Result<u8, CommentWriteError> {
        self.write(CommentWriteCall::Update(data))?;
        Ok(if self.unchanged.get() { 0 } else { 1 })
    }
    fn insert_new(&self, data: PhpValue) -> Result<u64, CommentWriteError> {
        self.write(CommentWriteCall::InsertNew(data.clone()))?;
        let id = self.new_id.get();
        if id > 0
            && !self.detached.get()
            && let Some(comments) = &self.comments
        {
            comments.insert(new_comment(id, &data));
        }
        Ok(id)
    }
    fn defer_counting(&self, defer: bool) -> Result<(), CommentWriteError> {
        self.write(CommentWriteCall::DeferCounting(defer))
    }
}

/// The template functions over [`FakeComments`]: the author and URL as stored, the link `<a href='{url}'>{author}</a>`,
/// the content as the excerpt, the classes given plus `comment`, and `https://example.test/?p={post}#comment-{id}`.
pub struct FakeCommentTemplates {
    pub comments: Rc<FakeComments>,
}

impl FakeCommentTemplates {
    fn with<T>(&self, id: u64, read: impl FnOnce(&Comment) -> T) -> Result<T, CommentError> {
        self.comments
            .comments
            .borrow()
            .get(&id)
            .map(read)
            .ok_or_else(|| CommentError::Database(format!("no comment {id}")))
    }
}

impl CommentTemplates for FakeCommentTemplates {
    fn author(&self, id: u64) -> Result<String, CommentError> {
        self.with(id, |c| c.author.clone())
    }
    fn author_url(&self, id: u64) -> Result<String, CommentError> {
        self.with(id, |c| c.author_url.clone())
    }
    fn author_link(&self, id: u64) -> Result<String, CommentError> {
        self.with(id, |c| {
            format!("<a href='{}'>{}</a>", c.author_url, c.author)
        })
    }
    fn excerpt(&self, id: u64) -> Result<String, CommentError> {
        self.with(id, |c| c.content.clone())
    }
    fn classes(&self, classes: &[String], id: u64) -> Result<Vec<String>, CommentError> {
        self.with(id, |_| {
            classes
                .iter()
                .cloned()
                .chain(["comment".to_owned()])
                .collect()
        })
    }
    fn link(&self, id: u64) -> Result<String, CommentError> {
        self.with(id, |c| {
            format!("https://example.test/?p={}#comment-{id}", c.post_id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writes(approved: &str) -> FakeCommentWrites {
        let comments = Rc::new(FakeComments::default());
        comments.insert(comment(7, 3, approved));
        FakeCommentWrites {
            comments: Some(comments),
            ..FakeCommentWrites::default()
        }
    }

    fn approved(w: &FakeCommentWrites) -> Option<String> {
        let comments = w.comments.as_ref().unwrap().comments.borrow();
        comments.get(&7).map(|c| c.approved.clone())
    }

    #[test]
    fn untrash_and_unspam_restore_the_kept_status() {
        for (set_aside, restore) in [
            (
                FakeCommentWrites::trash as fn(&FakeCommentWrites, u64) -> _,
                FakeCommentWrites::untrash as fn(&FakeCommentWrites, u64) -> _,
            ),
            (FakeCommentWrites::spam, FakeCommentWrites::unspam),
        ] {
            let w = writes("1");
            assert_eq!(set_aside(&w, 7), Ok(true));
            assert_eq!(restore(&w, 7), Ok(true));
            assert_eq!(approved(&w).as_deref(), Some("1"));
            assert!(w.trash_meta.borrow().is_empty());
        }
        // A non-forced delete trashes, and untrash restores.
        let w = writes("1");
        assert_eq!(w.delete(7, false), Ok(true));
        assert_eq!(approved(&w).as_deref(), Some("trash"));
        assert_eq!(w.untrash(7), Ok(true));
        assert_eq!(approved(&w).as_deref(), Some("1"));
        // Nothing kept: `"0"`.
        let w = writes("trash");
        assert_eq!(w.untrash(7), Ok(true));
        assert_eq!(approved(&w).as_deref(), Some("0"));
    }

    #[test]
    fn set_status_to_trash_or_spam_keeps_no_meta() {
        for status in [SetStatus::Trash, SetStatus::Spam] {
            let w = writes("1");
            assert_eq!(w.set_status(7, status, false), Ok(true));
            assert!(w.trash_meta.borrow().is_empty(), "{status:?}");
            // So untrash or unspam has nothing to restore: `"0"`.
            assert_eq!(w.untrash(7), Ok(true));
            assert_eq!(approved(&w).as_deref(), Some("0"));
        }
    }

    #[test]
    fn a_write_to_the_same_status_is_falsy_and_keeps_the_meta() {
        // Trash on a trashed comment: no row updated, the kept status stays.
        let w = writes("1");
        assert_eq!(w.trash(7), Ok(true));
        assert_eq!(w.trash(7), Ok(false));
        assert_eq!(w.trash_meta.borrow().get(&7).map(String::as_str), Some("1"));
        assert_eq!(w.set_status(7, SetStatus::Trash, false), Ok(false));
        assert_eq!(w.untrash(7), Ok(true));
        assert_eq!(approved(&w).as_deref(), Some("1"));
        // Spam on spam.
        let w = writes("spam");
        assert_eq!(w.spam(7), Ok(false));
        assert!(w.trash_meta.borrow().is_empty());
        // Approve on approved, hold on pending.
        assert_eq!(
            writes("1").set_status(7, SetStatus::Approve, false),
            Ok(false)
        );
        assert_eq!(writes("0").set_status(7, SetStatus::Hold, false), Ok(false));
        // Untrash restoring the status the comment has (`"0"` kept, or none): falsy, the meta kept.
        let w = writes("0");
        w.trash_meta.borrow_mut().insert(7, "0".to_owned());
        assert_eq!(w.untrash(7), Ok(false));
        assert_eq!(w.unspam(7), Ok(false));
        assert_eq!(w.trash_meta.borrow().get(&7).map(String::as_str), Some("0"));
        assert_eq!(approved(&w).as_deref(), Some("0"));
    }

    #[test]
    fn refuse_fails_every_write() {
        let w = writes("1");
        let error = CommentWriteError::Failed(CommentError::Database("down".to_owned()));
        *w.refuse.borrow_mut() = Some(error.clone());
        assert_eq!(
            w.set_status(7, SetStatus::Approve, false),
            Err(error.clone())
        );
        assert_eq!(w.trash(7), Err(error.clone()));
        assert_eq!(w.untrash(7), Err(error.clone()));
        assert_eq!(w.spam(7), Err(error.clone()));
        assert_eq!(w.unspam(7), Err(error.clone()));
        assert_eq!(w.delete(7, false), Err(error.clone()));
        assert_eq!(w.update(PhpValue::Null), Err(error.clone()));
        assert_eq!(w.insert_new(PhpValue::Null), Err(error.clone()));
        assert_eq!(w.defer_counting(true), Err(error));
        assert_eq!(w.calls.borrow().len(), 9);
        assert_eq!(approved(&w).as_deref(), Some("1"));
    }
}

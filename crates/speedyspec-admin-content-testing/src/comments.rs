//! The comments area's fakes: comments by id (each read counted), the counts, the comment writes (each call recorded
//! and written to the journal) and the template functions over the same comments.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_php_serialize::PhpValue;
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
    fn ids(&self, _: PhpValue) -> Result<Vec<u64>, CommentError> {
        self.failing()?;
        Ok(self.comments.borrow().keys().copied().collect())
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
        Ok(Vec::new())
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
/// answering `new_id`) and changes the comment in `comments`, when set, as WordPress would: `approve` gives `"1"`,
/// `hold` `"0"`, spam and trash their own; untrash and unspam give `"0"`; delete without `force` trashes a comment not
/// in the Trash or spam and removes the rest. While `refuse` is set every write answers its error; while `falsy` is
/// set the status writes answer `false` and change nothing.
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
}

impl FakeCommentWrites {
    fn record(&self, call: CommentWriteCall) {
        self.journal
            .borrow_mut()
            .push(format!("comment_writes:{call:?}"));
        self.calls.borrow_mut().push(call);
    }

    /// A status write of comment `id`: recorded, then refused, falsy, or `approved` stored.
    fn status_write(
        &self,
        call: CommentWriteCall,
        id: u64,
        approved: &str,
    ) -> Result<bool, CommentWriteError> {
        self.record(call);
        if let Some(error) = self.refuse.borrow().clone() {
            return Err(error);
        }
        if self.falsy.get() {
            return Ok(false);
        }
        if let Some(comments) = &self.comments
            && let Some(comment) = comments.comments.borrow_mut().get_mut(&id)
        {
            comment.approved = approved.to_owned();
        }
        Ok(true)
    }
}

impl CommentWrites for FakeCommentWrites {
    fn set_status(&self, id: u64, status: SetStatus, _: bool) -> Result<bool, CommentWriteError> {
        let approved = match status {
            SetStatus::Approve => "1",
            SetStatus::Hold => "0",
            SetStatus::Spam => "spam",
            SetStatus::Trash => "trash",
        };
        self.status_write(CommentWriteCall::SetStatus(id, status), id, approved)
    }
    fn trash(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.status_write(CommentWriteCall::Trash(id), id, "trash")
    }
    fn untrash(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.status_write(CommentWriteCall::Untrash(id), id, "0")
    }
    fn spam(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.status_write(CommentWriteCall::Spam(id), id, "spam")
    }
    fn unspam(&self, id: u64) -> Result<bool, CommentWriteError> {
        self.status_write(CommentWriteCall::Unspam(id), id, "0")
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
            return self.status_write(CommentWriteCall::Delete(id, force), id, "trash");
        }
        let deleted = self.status_write(CommentWriteCall::Delete(id, force), id, "")?;
        if deleted && let Some(comments) = &self.comments {
            comments.comments.borrow_mut().remove(&id);
        }
        Ok(deleted)
    }
    fn update(&self, data: PhpValue) -> Result<u8, CommentWriteError> {
        self.record(CommentWriteCall::Update(data));
        Ok(1)
    }
    fn insert_new(&self, data: PhpValue) -> Result<u64, CommentWriteError> {
        self.record(CommentWriteCall::InsertNew(data));
        Ok(self.new_id.get())
    }
    fn defer_counting(&self, defer: bool) -> Result<(), CommentWriteError> {
        self.record(CommentWriteCall::DeferCounting(defer));
        Ok(())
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

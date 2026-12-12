//! The links area's fakes: the bookmark reads and writes, each call counted and written to the journal.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_links_contracts::{Bookmark, BookmarkError, BookmarkWrites, Bookmarks};

use crate::Journal;

/// A link named `name` at `url`, visible, in no category.
pub fn bookmark(id: u64, name: &str, url: &str) -> Bookmark {
    Bookmark {
        id,
        url: url.to_owned(),
        name: name.to_owned(),
        image: String::new(),
        target: String::new(),
        description: String::new(),
        visible: "Y".to_owned(),
        owner: 1,
        rating: 0,
        updated: "0000-00-00 00:00:00".to_owned(),
        rel: String::new(),
        notes: String::new(),
        rss: String::new(),
        categories: Vec::new(),
    }
}

/// The bookmark reads: links by id, every `get` recorded (`get:{id}`).
#[derive(Default)]
pub struct FakeBookmarks {
    pub links: RefCell<BTreeMap<u64, Bookmark>>,
    pub calls: RefCell<Vec<String>>,
    /// Makes every read fail.
    pub fail: Cell<bool>,
}

impl FakeBookmarks {
    /// Adds `link` under its own id.
    pub fn insert(&self, link: Bookmark) {
        self.links.borrow_mut().insert(link.id, link);
    }
}

impl Bookmarks for FakeBookmarks {
    fn get(&self, id: u64) -> Result<Option<Bookmark>, BookmarkError> {
        self.calls.borrow_mut().push(format!("get:{id}"));
        if self.fail.get() {
            return Err(BookmarkError::Database("bookmarks".to_owned()));
        }
        Ok(self.links.borrow().get(&id).cloned())
    }
}

/// One bookmark write: the method (`insert`, `update`, `delete`, `set_categories`), the link (0 for an insert) and
/// the link data (`null` for a delete or a categories write).
#[derive(Clone, Debug, PartialEq)]
pub struct BookmarkWriteCall {
    pub method: &'static str,
    pub id: u64,
    pub linkdata: PhpValue,
}

/// The bookmark writes: every call recorded (and written to the journal as `{method}_link`). An insert with a
/// non-empty `link_url` gets the next id (from 10), one without answers 0, as `wp_insert_link()`; an update answers
/// its `link_id`; a delete answers `true`. With `fail`, every write throws.
#[derive(Default)]
pub struct FakeBookmarkWrites {
    pub calls: RefCell<Vec<BookmarkWriteCall>>,
    pub fail: Cell<bool>,
    /// The inserts so far, for the next id.
    pub inserted: Cell<u64>,
    pub journal: Journal,
}

impl FakeBookmarkWrites {
    /// How many calls of `method` were made.
    pub fn count(&self, method: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.method == method)
            .count()
    }

    /// The link data of the `n`th call.
    pub fn linkdata(&self, n: usize) -> PhpValue {
        self.calls.borrow()[n].linkdata.clone()
    }

    fn record(
        &self,
        method: &'static str,
        id: u64,
        linkdata: PhpValue,
    ) -> Result<(), BookmarkError> {
        self.journal.borrow_mut().push(format!("{method}_link"));
        self.calls.borrow_mut().push(BookmarkWriteCall {
            method,
            id,
            linkdata,
        });
        if self.fail.get() {
            return Err(BookmarkError::Thrown("Exception: link write".to_owned()));
        }
        Ok(())
    }
}

/// `$linkdata[ $key ]`, when it is a string.
fn field(linkdata: &PhpValue, key: &str) -> Option<String> {
    let PhpValue::Array(entries) = linkdata else {
        return None;
    };
    entries.iter().find_map(|(k, v)| match (k, v) {
        (speedyspec_php_serialize::PhpKey::Str(k), PhpValue::Str(v)) if k == key.as_bytes() => {
            Some(String::from_utf8_lossy(v).into_owned())
        }
        _ => None,
    })
}

/// `$linkdata['link_id']`, when it is an integer.
fn link_id(linkdata: &PhpValue) -> u64 {
    let PhpValue::Array(entries) = linkdata else {
        return 0;
    };
    entries
        .iter()
        .find_map(|(k, v)| match (k, v) {
            (speedyspec_php_serialize::PhpKey::Str(k), PhpValue::Int(id)) if k == b"link_id" => {
                u64::try_from(*id).ok()
            }
            _ => None,
        })
        .unwrap_or(0)
}

impl BookmarkWrites for FakeBookmarkWrites {
    fn insert(&self, linkdata: PhpValue) -> Result<u64, BookmarkError> {
        let has_url = field(&linkdata, "link_url").is_some_and(|url| !url.is_empty());
        self.record("insert", 0, linkdata)?;
        if !has_url {
            return Ok(0);
        }
        self.inserted.set(self.inserted.get() + 1);
        Ok(10 + self.inserted.get())
    }

    fn update(&self, linkdata: PhpValue) -> Result<u64, BookmarkError> {
        let id = link_id(&linkdata);
        self.record("update", id, linkdata)?;
        Ok(id)
    }

    fn delete(&self, id: u64) -> Result<bool, BookmarkError> {
        self.record("delete", id, PhpValue::Null)?;
        Ok(true)
    }

    fn set_categories(&self, id: u64, _: &[u64]) -> Result<(), BookmarkError> {
        self.record("set_categories", id, PhpValue::Null)
    }
}

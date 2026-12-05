//! The pages the reading screen reads, faked: whether the site has pages, and the classic selector's choices (with
//! `list_pages` already applied, as the port applies it).

use std::cell::RefCell;

use speedyspec_wp_posts_contracts::{PageChoice, PageChoices, PostError};

use super::Log;

/// `get_pages()` walked by `Walker_PageDropdown`: the published pages given, in the walker's order.
pub struct Pages {
    pub log: Log,
    pub pages: RefCell<Vec<PageChoice>>,
}

impl Pages {
    pub fn new(log: Log) -> Pages {
        Pages {
            log,
            pages: RefCell::default(),
        }
    }

    /// Sets the pages: each `(id, label, depth)`.
    pub fn set(&self, pages: &[(u64, &str, u32)]) {
        *self.pages.borrow_mut() = pages
            .iter()
            .map(|(value, label, depth)| PageChoice {
                value: *value,
                label: (*label).to_owned(),
                depth: *depth,
            })
            .collect();
    }
}

impl PageChoices for Pages {
    fn has_pages(&self) -> Result<bool, PostError> {
        self.log.borrow_mut().push("has_pages".into());
        Ok(!self.pages.borrow().is_empty())
    }

    fn dropdown(&self, statuses: &[&str]) -> Result<Vec<PageChoice>, PostError> {
        self.log
            .borrow_mut()
            .push(format!("dropdown {}", statuses.join(",")));
        Ok(self.pages.borrow().clone())
    }
}

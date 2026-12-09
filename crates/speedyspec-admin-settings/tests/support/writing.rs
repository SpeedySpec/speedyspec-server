//! The area ports the writing screen reads, faked: the term dropdowns (with `list_cats` already applied, as the port
//! applies it) and the post formats.

use std::cell::RefCell;
use std::collections::HashMap;

use speedyspec_wp_posts_contracts::PostFormats;
use speedyspec_wp_taxonomy_contracts::{TaxonomyError, TermChoice, TermChoices};

use super::Log;

/// `get_terms()` walked by `Walker_CategoryDropdown`: the choices given for each taxonomy, in the walker's order.
pub struct Terms {
    pub log: Log,
    pub by_taxonomy: RefCell<HashMap<String, Vec<TermChoice>>>,
}

impl Terms {
    pub fn new(log: Log) -> Terms {
        Terms {
            log,
            by_taxonomy: RefCell::default(),
        }
    }

    /// Sets the dropdown of `taxonomy`: each `(id, label, depth)`.
    pub fn set(&self, taxonomy: &str, terms: &[(u64, &str, u32)]) {
        let choices = terms
            .iter()
            .map(|(value, label, depth)| TermChoice {
                value: *value,
                label: (*label).to_owned(),
                depth: *depth,
            })
            .collect();
        self.by_taxonomy
            .borrow_mut()
            .insert(taxonomy.to_owned(), choices);
    }
}

impl TermChoices for Terms {
    fn dropdown(&self, taxonomy: &str) -> Result<Vec<TermChoice>, TaxonomyError> {
        self.log.borrow_mut().push(format!("dropdown {taxonomy}"));
        Ok(self
            .by_taxonomy
            .borrow()
            .get(taxonomy)
            .cloned()
            .unwrap_or_default())
    }
}

/// `get_post_format_strings()`: WordPress's ten formats, `standard` first.
pub struct Formats;

impl PostFormats for Formats {
    fn strings(&self) -> Vec<(String, String)> {
        [
            ("standard", "Standard"),
            ("aside", "Aside"),
            ("chat", "Chat"),
            ("gallery", "Gallery"),
            ("link", "Link"),
            ("image", "Image"),
            ("quote", "Quote"),
            ("status", "Status"),
            ("video", "Video"),
            ("audio", "Audio"),
        ]
        .iter()
        .map(|(slug, label)| ((*slug).to_owned(), (*label).to_owned()))
        .collect()
    }
}

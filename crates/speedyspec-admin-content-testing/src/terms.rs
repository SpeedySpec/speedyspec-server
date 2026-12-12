//! The terms area's fakes: the term reads and writes, each call counted and written to the journal, and the
//! registered taxonomies the term screens read (`show_ui`, `hierarchical`, `cap`, `labels->not_found`).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{
    TaxonomyError, TaxonomyName, TaxonomyObject, TaxonomyState, Term, TermDeleted, TermIds,
    TermLookup, TermRefusal, TermWriteError, TermWrites, Terms,
};

use crate::{ADMIN, FakeTaxonomies, Journal};

fn text(s: &str) -> PhpValue {
    PhpValue::Str(s.as_bytes().to_vec())
}

fn object(properties: &[(&str, PhpValue)]) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".to_owned(),
        properties: properties
            .iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v.clone()))
            .collect(),
    }
}

/// A taxonomy's term capabilities: `manage_terms`, `edit_terms`, `delete_terms`, `assign_terms`.
pub type TermCapNames<'a> = [&'a str; 4];

/// WordPress's capabilities of `category` and `post_tag`, and those `register_taxonomy()` gives any other.
pub fn default_term_caps(name: &str) -> TermCapNames<'static> {
    match name {
        "category" => [
            "manage_categories",
            "edit_categories",
            "delete_categories",
            "assign_categories",
        ],
        "post_tag" => [
            "manage_post_tags",
            "edit_post_tags",
            "delete_post_tags",
            "assign_post_tags",
        ],
        _ => [
            "manage_categories",
            "manage_categories",
            "manage_categories",
            "edit_posts",
        ],
    }
}

impl FakeTaxonomies {
    /// Registers `name` as the term screens read it: shown in the admin or not, hierarchical or flat, with `caps`
    /// and the label `not_found` "No {name} found.".
    pub fn add_term_taxonomy(
        &self,
        name: &str,
        show_ui: bool,
        hierarchical: bool,
        caps: TermCapNames<'_>,
    ) {
        let state = TaxonomyState {
            name: text(name),
            show_ui: PhpValue::Bool(show_ui),
            hierarchical: PhpValue::Bool(hierarchical),
            labels: object(&[("not_found", text(&format!("No {name} found.")))]),
            cap: object(&[
                ("manage_terms", text(caps[0])),
                ("edit_terms", text(caps[1])),
                ("delete_terms", text(caps[2])),
                ("assign_terms", text(caps[3])),
            ]),
            ..TaxonomyState::default()
        };
        self.list.borrow_mut().push(TaxonomyObject {
            name: TaxonomyName::new(name.as_bytes().to_vec()),
            state,
        });
    }

    /// Registers `category` (hierarchical) and `post_tag` (flat), shown in the admin, with WordPress's capabilities.
    pub fn add_core_term_taxonomies(&self) {
        self.add_term_taxonomy("category", true, true, default_term_caps("category"));
        self.add_term_taxonomy("post_tag", true, false, default_term_caps("post_tag"));
    }
}

/// A term of `taxonomy` named `name`, its slug the name in lower case.
pub fn term(id: u64, taxonomy: &str, name: &str, parent: u64) -> Term {
    Term {
        term_id: id,
        name: name.to_owned(),
        slug: name.to_lowercase(),
        term_group: 0,
        term_taxonomy_id: id,
        taxonomy: taxonomy.to_owned(),
        description: String::new(),
        parent,
        count: 0,
    }
}

/// The term reads: terms by id, their ancestors, the names a search finds; every call recorded (`get:{id}:{tax}`,
/// `ancestors:{id}:{tax}`, `search:{tax}:{like}:{number}`, `edit_link:{id}:{tax}`).
#[derive(Default)]
pub struct FakeTerms {
    pub terms: RefCell<BTreeMap<u64, Term>>,
    /// What `get` answers instead of a lookup.
    pub refusal: RefCell<Option<TermRefusal>>,
    /// What the next `get` calls answer, in order, before `refusal` and the stored terms.
    pub lookups: RefCell<VecDeque<TermLookup>>,
    pub ancestors: RefCell<BTreeMap<u64, Vec<u64>>>,
    /// The names the search looks in.
    pub names: RefCell<Vec<String>>,
    /// Makes every read fail.
    pub fail: Cell<bool>,
    pub calls: RefCell<Vec<String>>,
    pub journal: Journal,
}

impl FakeTerms {
    /// Adds `term` under its own id.
    pub fn insert(&self, term: Term) {
        self.terms.borrow_mut().insert(term.term_id, term);
    }

    /// How many calls of `method` were made.
    pub fn count(&self, method: &str) -> usize {
        let prefix = format!("{method}:");
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with(&prefix))
            .count()
    }

    fn record(&self, call: String) -> Result<(), TaxonomyError> {
        self.calls.borrow_mut().push(call);
        if self.fail.get() {
            return Err(TaxonomyError::Database("terms".to_owned()));
        }
        Ok(())
    }
}

impl Terms for FakeTerms {
    fn get(&self, term_id: u64, taxonomy: &str) -> Result<TermLookup, TaxonomyError> {
        self.record(format!("get:{term_id}:{taxonomy}"))?;
        if let Some(lookup) = self.lookups.borrow_mut().pop_front() {
            return Ok(lookup);
        }
        if let Some(refusal) = self.refusal.borrow().clone() {
            return Ok(TermLookup::Refused(refusal));
        }
        Ok(match self.terms.borrow().get(&term_id) {
            Some(term) if term.taxonomy == taxonomy => TermLookup::Found(term.clone()),
            _ => TermLookup::Missing,
        })
    }

    fn ancestors(&self, term_id: u64, taxonomy: &str) -> Result<Vec<u64>, TaxonomyError> {
        self.record(format!("ancestors:{term_id}:{taxonomy}"))?;
        Ok(self
            .ancestors
            .borrow()
            .get(&term_id)
            .cloned()
            .unwrap_or_default())
    }

    fn search_names(
        &self,
        taxonomy: &str,
        name_like: &str,
        number: u64,
    ) -> Result<Vec<String>, TaxonomyError> {
        self.record(format!("search:{taxonomy}:{name_like}:{number}"))?;
        let like = name_like.to_lowercase();
        let names = self.names.borrow();
        let found = names
            .iter()
            .filter(|n| n.to_lowercase().contains(&like))
            .cloned();
        Ok(match usize::try_from(number) {
            Ok(0) | Err(_) => found.collect(),
            Ok(n) => found.take(n).collect(),
        })
    }

    fn edit_link(&self, term_id: u64, taxonomy: &str) -> Result<Option<String>, TaxonomyError> {
        self.record(format!("edit_link:{term_id}:{taxonomy}"))?;
        Ok(self.terms.borrow().contains_key(&term_id).then(|| {
            format!("{ADMIN}term.php?taxonomy={taxonomy}&tag_ID={term_id}&post_type=post")
        }))
    }
}

/// One term write: the method (`insert`, `update`, `delete`), the term (0 for an insert), the name (an insert's),
/// the taxonomy and the arguments (`null` for a delete).
#[derive(Clone, Debug, PartialEq)]
pub struct TermWriteCall {
    pub method: &'static str,
    pub term_id: u64,
    pub name: String,
    pub taxonomy: String,
    pub args: PhpValue,
}

/// How a fake term write answers.
#[derive(Clone, Debug, Default)]
pub enum TermWriteAnswer {
    /// Inserts get the next id (from 100), updates keep theirs, deletes answer `true`.
    #[default]
    Done,
    /// The `WP_Error`.
    Refused(TermRefusal),
    /// A failure the write cannot hide.
    Failed,
    /// What a delete answers.
    Deleted(TermDeleted),
}

/// The term writes: every call recorded (and written to the journal as `{method}_term`), answered as `answer` says.
#[derive(Default)]
pub struct FakeTermWrites {
    pub calls: RefCell<Vec<TermWriteCall>>,
    pub answer: RefCell<TermWriteAnswer>,
    /// The names an insert refuses with `term_exists`, as `wp_insert_term()` refuses a duplicate.
    pub existing: RefCell<Vec<String>>,
    /// The next inserted term's id, after 100.
    pub inserted: Cell<u64>,
    pub journal: Journal,
}

impl FakeTermWrites {
    /// How many calls of `method` were made.
    pub fn count(&self, method: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.method == method)
            .count()
    }

    fn record(&self, call: TermWriteCall) -> Result<(), TermWriteError> {
        self.journal
            .borrow_mut()
            .push(format!("{}_term", call.method));
        self.calls.borrow_mut().push(call);
        match self.answer.borrow().clone() {
            TermWriteAnswer::Refused(refusal) => Err(TermWriteError::Refused(refusal)),
            TermWriteAnswer::Failed => Err(TermWriteError::Failed(TaxonomyError::Database(
                "term writes".to_owned(),
            ))),
            TermWriteAnswer::Done | TermWriteAnswer::Deleted(_) => Ok(()),
        }
    }
}

impl TermWrites for FakeTermWrites {
    fn insert(
        &self,
        name: &str,
        taxonomy: &str,
        args: PhpValue,
    ) -> Result<TermIds, TermWriteError> {
        self.record(TermWriteCall {
            method: "insert",
            term_id: 0,
            name: name.to_owned(),
            taxonomy: taxonomy.to_owned(),
            args,
        })?;
        if self.existing.borrow().iter().any(|n| n == name) {
            return Err(TermWriteError::Refused(TermRefusal {
                code: "term_exists".to_owned(),
                message: "A term with the name provided already exists in this taxonomy."
                    .to_owned(),
                data: PhpValue::Null,
            }));
        }
        self.inserted.set(self.inserted.get() + 1);
        let id = 100 + self.inserted.get();
        Ok(TermIds {
            term_id: id,
            term_taxonomy_id: id,
        })
    }

    fn update(
        &self,
        term_id: u64,
        taxonomy: &str,
        args: PhpValue,
    ) -> Result<TermIds, TermWriteError> {
        self.record(TermWriteCall {
            method: "update",
            term_id,
            name: String::new(),
            taxonomy: taxonomy.to_owned(),
            args,
        })?;
        Ok(TermIds {
            term_id,
            term_taxonomy_id: term_id,
        })
    }

    fn delete(&self, term_id: u64, taxonomy: &str) -> Result<TermDeleted, TermWriteError> {
        self.record(TermWriteCall {
            method: "delete",
            term_id,
            name: String::new(),
            taxonomy: taxonomy.to_owned(),
            args: PhpValue::Null,
        })?;
        Ok(match *self.answer.borrow() {
            TermWriteAnswer::Deleted(deleted) => deleted,
            _ => TermDeleted::Deleted,
        })
    }
}

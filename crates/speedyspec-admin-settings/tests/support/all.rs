//! The options table All Settings reads, faked: the rows in the order the database gives them (as set, never sorted
//! here), each with the value the world stores now, so a save's writes show in the fresh rows.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_settings_contracts::{OptionRow, OptionRows, SettingsApiError};

use super::World;

/// `SELECT * FROM $wpdb->options ORDER BY option_name`: the names in the order set, valued from the world's options.
pub struct Rows {
    pub world: Rc<World>,
    pub names: RefCell<Vec<String>>,
}

impl Rows {
    pub fn new(world: Rc<World>) -> Rows {
        Rows {
            world,
            names: RefCell::default(),
        }
    }

    /// Stores `raw` under `name` as the table holds it, and lists the row after the others.
    pub fn store(&self, name: &str, raw: &str) {
        self.world
            .options
            .borrow_mut()
            .insert(name.to_owned(), HookValue::Str(raw.to_owned()));
        let mut names = self.names.borrow_mut();
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    }
}

impl OptionRows for Rows {
    fn all(&self) -> Result<Vec<OptionRow>, SettingsApiError> {
        self.world.note("rows");
        let options = self.world.options.borrow();
        Ok(self
            .names
            .borrow()
            .iter()
            .filter_map(|name| {
                let value = match options.get(name)? {
                    HookValue::Str(s) => s.clone(),
                    HookValue::Int(i) => i.to_string(),
                    _ => String::new(),
                };
                Some(OptionRow {
                    name: name.clone(),
                    value,
                })
            })
            .collect())
    }
}

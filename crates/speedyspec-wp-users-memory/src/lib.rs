//! `MemoryUserRepository` (Repository): `wp_users` held in memory, for tests and for callers with no database.
//!
//! It compares bytes exactly and keeps the rows in the order given. Case and canonical forms belong to the SQL
//! repository's collation (MySQL's `user_login = 'ADMIN'` matches `admin`) and to `sanitize_user()` before the
//! lookup, not to this store.

use std::cell::RefCell;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::{
    Redacted, User, UserChanges, UserError, UserField, UserId, UserRepository,
};

/// The users table in memory.
pub struct MemoryUserRepository {
    rows: RefCell<Vec<User>>,
}

impl MemoryUserRepository {
    /// A store holding `rows`, in that order.
    pub fn new(rows: Vec<User>) -> Self {
        Self {
            rows: RefCell::new(rows),
        }
    }
}

/// A value as the text a column holds: a string as it is, a number as PHP prints it, `true` as `1`, `false` and `null`
/// as nothing.
fn text(value: &PhpValue) -> Vec<u8> {
    match value {
        PhpValue::Str(bytes) => bytes.clone(),
        PhpValue::Int(n) => n.to_string().into_bytes(),
        PhpValue::Float(f) => f.to_string().into_bytes(),
        PhpValue::Bool(true) => b"1".to_vec(),
        _ => Vec::new(),
    }
}

/// Writes the changes into a row; a column the row lacks is kept in `extra`.
fn apply(user: &mut User, changes: &UserChanges) {
    for (column, value) in &changes.0 {
        let bytes = text(value);
        let number = || {
            std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| t.parse().ok())
                .unwrap_or(0)
        };
        match column.as_slice() {
            b"user_login" => user.login = bytes,
            b"user_pass" => user.pass = Redacted::new(bytes),
            b"user_nicename" => user.nicename = bytes,
            b"user_email" => user.email = bytes,
            b"user_url" => user.url = bytes,
            b"user_registered" => user.registered = bytes,
            b"user_activation_key" => user.activation_key = Redacted::new(bytes),
            b"user_status" => user.status = number(),
            b"display_name" => user.display_name = bytes,
            b"spam" => user.spam = Some(number()),
            b"deleted" => user.deleted = Some(number()),
            _ => match user.extra.iter_mut().find(|(c, _)| c == column) {
                Some(slot) => slot.1 = Some(bytes),
                None => user.extra.push((column.clone(), Some(bytes))),
            },
        }
    }
}

fn matches(user: &User, field: UserField, value: &[u8]) -> bool {
    match field {
        UserField::Id => user.id.0.to_string().as_bytes() == value,
        UserField::Login => user.login == value,
        UserField::Slug => user.nicename == value,
        UserField::Email => user.email == value,
    }
}

impl UserRepository for MemoryUserRepository {
    fn engine(&self) -> String {
        "memory".into()
    }

    fn find_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        Ok(self
            .rows
            .borrow()
            .iter()
            .find(|user| matches(user, field, value))
            .cloned())
    }

    fn find_many(&self, ids: &[UserId]) -> Result<Vec<User>, UserError> {
        Ok(self
            .rows
            .borrow()
            .iter()
            .filter(|user| ids.contains(&user.id))
            .cloned()
            .collect())
    }

    fn insert(&self, row: &UserChanges) -> Result<UserId, UserError> {
        let mut rows = self.rows.borrow_mut();
        let id = rows.iter().map(|u| u.id.0).max().unwrap_or(0) + 1;
        let mut user = User {
            id: UserId(id),
            login: Vec::new(),
            pass: Redacted::default(),
            nicename: Vec::new(),
            email: Vec::new(),
            url: Vec::new(),
            registered: b"0000-00-00 00:00:00".to_vec(),
            activation_key: Redacted::default(),
            status: 0,
            display_name: Vec::new(),
            spam: None,
            deleted: None,
            extra: Vec::new(),
        };
        apply(&mut user, row);
        rows.push(user);
        Ok(UserId(id))
    }

    fn update(&self, id: UserId, changes: &UserChanges) -> Result<(), UserError> {
        if let Some(user) = self.rows.borrow_mut().iter_mut().find(|u| u.id == id) {
            apply(user, changes);
        }
        Ok(())
    }

    fn delete(&self, id: UserId) -> Result<bool, UserError> {
        let mut rows = self.rows.borrow_mut();
        let before = rows.len();
        rows.retain(|u| u.id != id);
        Ok(rows.len() != before)
    }

    fn nicename_owner(&self, nicename: &[u8], login: &[u8]) -> Result<Option<UserId>, UserError> {
        Ok(self
            .rows
            .borrow()
            .iter()
            .find(|u| u.nicename == nicename && u.login != login)
            .map(|u| u.id))
    }
}

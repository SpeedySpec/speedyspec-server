//! `MemoryUserRepository` (Repository): `wp_users` held in memory, for tests and for callers with no database.
//!
//! It compares bytes exactly and keeps the rows in the order given. Case and canonical forms belong to the SQL
//! repository's collation (MySQL's `user_login = 'ADMIN'` matches `admin`) and to `sanitize_user()` before the
//! lookup, not to this store.

use speedyspec_wp_users_contracts::{User, UserError, UserField, UserId, UserRepository};

/// The users table in memory.
pub struct MemoryUserRepository {
    rows: Vec<User>,
}

impl MemoryUserRepository {
    /// A store holding `rows`, in that order.
    pub fn new(rows: Vec<User>) -> Self {
        Self { rows }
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
            .iter()
            .find(|user| matches(user, field, value))
            .cloned())
    }

    fn find_many(&self, ids: &[UserId]) -> Result<Vec<User>, UserError> {
        Ok(self
            .rows
            .iter()
            .filter(|user| ids.contains(&user.id))
            .cloned()
            .collect())
    }
}

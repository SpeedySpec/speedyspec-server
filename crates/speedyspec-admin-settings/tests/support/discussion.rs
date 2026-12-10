//! The areas the discussion screen reads, faked: the avatars (an image URL and markup per default) and the current
//! user's `wp_users` row.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin_shell::ShellFailure;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::{Avatars, Redacted, User, UserError, UserField, UserId, Users};

use super::World;

/// `get_avatar_url()` and `get_avatar()`: a URL naming the email, size and default; a filter may die on one default
/// (kept for `take_failure`, as the helpers keep it).
pub struct Images {
    pub world: Rc<World>,
    /// The default whose avatar filters call `wp_die()` (`get_avatar_url()` and `get_avatar()`).
    pub dies_on: RefCell<Option<String>>,
    /// The default whose `get_avatar()` filter alone calls `wp_die()`.
    pub html_dies_on: RefCell<Option<String>>,
}

impl Images {
    pub fn new(world: Rc<World>) -> Images {
        Images {
            world,
            dies_on: RefCell::default(),
            html_dies_on: RefCell::default(),
        }
    }

    fn url(&self, email: &str, size: u32, default: &str, force_default: bool) -> String {
        if self.dies_on.borrow().as_deref() == Some(default) {
            *self.world.failure.borrow_mut() = Some(ShellFailure::Died {
                message: format!("avatar {default} died"),
                status: 500,
            });
        }
        let forced = if force_default { "y" } else { "n" };
        format!("https://avatar.test/{email}?s={size}&d={default}&f={forced}")
    }
}

impl Avatars for Images {
    fn avatar_url(&self, email: &str, size: u32, default: &str, force_default: bool) -> String {
        self.world.note(&format!("avatar_url {default}"));
        self.url(email, size, default, force_default)
    }

    fn avatar_html(&self, email: &str, size: u32, default: &str, force_default: bool) -> String {
        self.world.note(&format!("avatar_html {default}"));
        if self.html_dies_on.borrow().as_deref() == Some(default) {
            *self.world.failure.borrow_mut() = Some(ShellFailure::Died {
                message: format!("get_avatar {default} died"),
                status: 500,
            });
        }
        let url = self.url(email, size, default, force_default);
        format!("<img alt='' src='{url}' class='avatar avatar-{size} photo avatar-default' />")
    }
}

/// The `wp_users` table: user 1, `admin@example.org`.
pub struct Accounts;

impl Users for Accounts {
    fn data_by(&self, _: &PhpValue, _: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        unimplemented!()
    }

    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        if field != UserField::Id || value != b"1" {
            return Ok(None);
        }
        Ok(Some(User {
            id: UserId(1),
            login: b"admin".to_vec(),
            pass: Redacted::default(),
            nicename: b"admin".to_vec(),
            email: b"admin@example.org".to_vec(),
            url: Vec::new(),
            registered: b"2026-01-01 00:00:00".to_vec(),
            activation_key: Redacted::default(),
            status: 0,
            display_name: b"Admin".to_vec(),
            spam: None,
            deleted: None,
            extra: Vec::new(),
        }))
    }
}

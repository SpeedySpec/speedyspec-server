//! The ports the privacy screen reads and writes through, faked: the privacy policy's default content, the posts
//! area's insert (`wp_insert_post()`), and the classic admin that resolves `options-privacy.php` for a user.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminPath, ClassicAdmin};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{
    PostArg, PostError, PostId, PostObject, PostReturn, PostStatusName, PostWriteError, PostWrites,
    WriteResult,
};
use speedyspec_wp_privacy_contracts::PrivacyPolicy;

use super::World;

/// The suggested policy text the fake answers.
pub const DEFAULT_CONTENT: &str =
    "<h2>Who we are</h2><p>Our website address is: https://site.test.</p>";

/// `WP_Privacy_Policy_Content::get_default_content()`.
pub struct Policy(pub Rc<World>);

impl PrivacyPolicy for Policy {
    fn default_content(&self) -> String {
        self.0.note("default_content");
        DEFAULT_CONTENT.to_owned()
    }
}

/// `wp_insert_post()`: each insert gets the next id (from 42) and becomes a post of the world with its status, unless
/// the test makes it fail (`wp_insert_post_empty_content` answering true).
pub struct Inserts {
    pub world: Rc<World>,
    pub next: Cell<u64>,
    pub fails: Cell<bool>,
    /// Each insert's `$postarr` and its `wp_error` and `fire_after_hooks` flags.
    pub inserted: RefCell<Vec<(PhpValue, bool, bool)>>,
}

impl Inserts {
    pub fn new(world: Rc<World>) -> Inserts {
        Inserts {
            world,
            next: Cell::new(42),
            fails: Cell::new(false),
            inserted: RefCell::default(),
        }
    }
}

/// `$postarr[ $key ]` as text.
pub fn postarr_text(postarr: &PhpValue, key: &str) -> Option<String> {
    let PhpValue::Array(entries) = postarr else {
        return None;
    };
    entries.iter().find_map(|(k, v)| match (k, v) {
        (PhpKey::Str(k), PhpValue::Str(v)) if k == key.as_bytes() => {
            Some(String::from_utf8_lossy(v).into_owned())
        }
        _ => None,
    })
}

impl PostWrites for Inserts {
    fn insert(
        &self,
        postarr: PhpValue,
        wp_error: bool,
        fire_after_hooks: bool,
    ) -> Result<WriteResult, PostError> {
        self.world.note("insert");
        self.inserted
            .borrow_mut()
            .push((postarr.clone(), wp_error, fire_after_hooks));
        if self.fails.get() {
            return Ok(Err(PostWriteError::EmptyContent));
        }
        let id = self.next.get();
        self.next.set(id + 1);
        let status = postarr_text(&postarr, "post_status").unwrap_or_default();
        self.world.posts.borrow_mut().insert(id, status);
        Ok(Ok(PostId(id)))
    }
    fn update(&self, _: PhpValue, _: bool, _: bool) -> Result<WriteResult, PostError> {
        unimplemented!()
    }
    fn delete(&self, _: i64, _: bool) -> Result<PostReturn, PostError> {
        unimplemented!()
    }
    fn trash(&self, _: PostArg) -> Result<PostReturn, PostError> {
        unimplemented!()
    }
    fn untrash(&self, _: PostArg) -> Result<PostReturn, PostError> {
        unimplemented!()
    }
    fn publish(&self, _: PostArg) -> Result<(), PostError> {
        unimplemented!()
    }
    fn check_and_publish_future(&self, _: PostArg) -> Result<(), PostError> {
        unimplemented!()
    }
    fn transition(
        &self,
        _: &PostStatusName,
        _: &PostStatusName,
        _: &PostObject,
    ) -> Result<PostObject, PostError> {
        unimplemented!()
    }
    fn stick(&self, _: i64) -> Result<(), PostError> {
        unimplemented!()
    }
    fn unstick(&self, _: i64) -> Result<(), PostError> {
        unimplemented!()
    }
    fn add_ping(&self, _: PostArg, _: &PhpValue) -> Result<Option<u64>, PostError> {
        unimplemented!()
    }
    fn set_post_type(&self, _: i64, _: &PhpValue) -> Result<Option<u64>, PostError> {
        unimplemented!()
    }
    fn delete_auto_drafts(&self) -> Result<(), PostError> {
        unimplemented!()
    }
}

/// The classic admin: `wp_admin_resolve_legacy_page()` finds a classic screen for a user with `manage_options` (the
/// Settings menu needs it), and none for anyone else.
pub struct Classic(pub Rc<World>);

impl ClassicAdmin for Classic {
    fn resolve_legacy(&self, path: &str, user: Option<u64>) -> Option<Value> {
        self.0.note(&format!("resolve_legacy {path}"));
        let admits = user == Some(1) && self.0.caps.borrow().iter().any(|c| c == "manage_options");
        admits.then(|| Value::map([("path", Value::from(path))]))
    }
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn user_can_access(&self, _: &AdminPath, _: Option<u64>) -> bool {
        unimplemented!()
    }
    fn page_title(&self) -> String {
        unimplemented!()
    }
    fn page_parent(&self) -> Option<String> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

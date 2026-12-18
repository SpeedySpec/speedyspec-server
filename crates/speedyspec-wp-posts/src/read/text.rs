//! post.php's label and text readers (7.2-RC2): `get_extended()` (L1091-L1112), `get_post_statuses()`,
//! `get_page_statuses()` and `_wp_privacy_statuses()` (L1368-L1414), and `get_post_mime_types()` (L3777-L3884) with
//! its `post_mime_types` filter, and `wp_is_post_revision()` (revision.php) for the meta wrappers. The rules are [`extended`](crate::extended), the status tables and
//! [`post_mime_types`](crate::post_mime_types); this is their use case on [`PostsApi`].

use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{PostError, PostId, PostRef, PostType};

use crate::{AuthorSqlPorts, PostsApi};

/// A label table as PHP holds it: `array( name => label, … )`.
fn table(rows: Vec<(&'static str, String)>) -> PhpValue {
    PhpValue::Array(
        rows.into_iter()
            .map(|(k, v)| {
                (
                    PhpKey::Str(k.as_bytes().to_vec()),
                    PhpValue::Str(v.into_bytes()),
                )
            })
            .collect(),
    )
}

impl PostsApi {
    /// `get_extended( $post )`: `array( 'main' => …, 'extended' => …, 'more_text' => … )`.
    pub fn get_extended(&self, post: &PhpValue) -> Result<PhpValue, PostError> {
        let parts = crate::extended(&to_php_string(post));
        let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
        Ok(PhpValue::Array(vec![
            (key("main"), PhpValue::Str(parts.main)),
            (key("extended"), PhpValue::Str(parts.extended)),
            (key("more_text"), PhpValue::Str(parts.more_text)),
        ]))
    }

    /// `get_post_statuses()`.
    pub fn get_post_statuses(&self) -> Result<PhpValue, PostError> {
        Ok(table(crate::post_statuses(&*self.d.translator)?))
    }

    /// `get_page_statuses()`.
    pub fn get_page_statuses(&self) -> Result<PhpValue, PostError> {
        Ok(table(crate::page_statuses(&*self.d.translator)?))
    }

    /// `_wp_privacy_statuses()`.
    pub fn privacy_statuses(&self) -> Result<PhpValue, PostError> {
        Ok(table(crate::privacy_statuses(&*self.d.translator)?))
    }

    /// `wp_is_post_revision( $post )`: the parent of a revision (`0` for one with none), `None` (false) for any
    /// other post or none. The meta wrappers write to the parent this answers.
    pub fn wp_is_post_revision(&self, post: PostRef) -> Result<Option<PostId>, PostError> {
        Ok(self
            .get_post(post)?
            .as_ref()
            .and_then(crate::is_post_revision))
    }

    /// `get_posts_by_author_sql( $post_type, $full, $post_author, $public_only )`; `public_only` is
    /// `$public_only !== false`, `post_author` `None` for `null`.
    pub fn get_posts_by_author_sql(
        &self,
        post_type: &PhpValue,
        full: bool,
        post_author: Option<&PhpValue>,
        public_only: bool,
    ) -> Result<Vec<u8>, PostError> {
        crate::posts_by_author_sql(post_type, full, post_author, public_only, self)
    }

    /// `get_private_posts_cap_sql( $post_type )`.
    pub fn get_private_posts_cap_sql(&self, post_type: &PhpValue) -> Result<Vec<u8>, PostError> {
        crate::private_posts_cap_sql(post_type, self)
    }

    /// `get_post_mime_types()`, through `post_mime_types`.
    pub fn get_post_mime_types(&self) -> Result<PhpValue, PostError> {
        let ext_types = self.d.mime_lists.ext_types()?;
        let mime_types = self.d.mime_lists.mime_types()?;
        let types = crate::post_mime_types(&*self.d.translator, &ext_types, &mime_types)?;
        self.filter("post_mime_types", types, Vec::new)
    }
}

/// The clause's ports over the API's own (Adapter): the post type registry, the users functions and
/// [`AuthorSqlSupport`](crate::AuthorSqlSupport).
impl AuthorSqlPorts for PostsApi {
    fn post_type(&self, name: &str) -> Option<PostType> {
        self.d.types.post_type(name)
    }

    fn deprecated_capability(&self) -> Result<PhpValue, PostError> {
        self.d.author_sql.deprecated_capability()
    }

    fn current_user_can(&self, capability: &PhpValue) -> Result<bool, PostError> {
        self.d.users.current_user_can(capability)
    }

    fn is_user_logged_in(&self) -> Result<bool, PostError> {
        self.d.users.is_user_logged_in()
    }

    fn get_current_user_id(&self) -> Result<u64, PostError> {
        self.d.users.get_current_user_id()
    }

    fn prepare_author(&self, author: &PhpValue) -> Result<Vec<u8>, PostError> {
        self.d.author_sql.prepare_author(author)
    }
}

//! post.php's label and text readers (7.2-RC2): `get_extended()` (L1091-L1112), `get_post_statuses()`,
//! `get_page_statuses()` and `_wp_privacy_statuses()` (L1368-L1414), and `get_post_mime_types()` (L3777-L3884) with
//! its `post_mime_types` filter, and `wp_is_post_revision()` (revision.php) for the meta wrappers. The rules are [`extended`](crate::extended), the status tables and
//! [`post_mime_types`](crate::post_mime_types); this is their use case on [`PostsApi`].

use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{PostError, PostId, PostRef};

use crate::PostsApi;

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

    /// `get_post_mime_types()`, through `post_mime_types`.
    pub fn get_post_mime_types(&self) -> Result<PhpValue, PostError> {
        let ext_types = self.d.mime_lists.ext_types()?;
        let mime_types = self.d.mime_lists.mime_types()?;
        let types = crate::post_mime_types(&*self.d.translator, &ext_types, &mime_types)?;
        self.filter("post_mime_types", types, Vec::new)
    }
}

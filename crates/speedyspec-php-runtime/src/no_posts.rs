//! The post read API of a worker without a database: no post exists, and nothing else can be asked.
//!
//! The privacy routes read posts only to tell whether an id names a request ([`Posts::get`]). Without a database
//! there is no post to find, so it answers `None` (the id names nothing); every other read reports that no database
//! answers. Null Object.

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_posts_contracts::{
    Filter, MimeFilter, MimeType, Post, PostError, PostId, PostRef, PostStatusName, PostTypeArg,
    PostTypeName, Posts,
};

/// [`Posts`] over no database.
pub struct NoPosts;

fn unavailable<T>() -> Result<T, PostError> {
    Err(PostError::Db("no database answers".to_owned()))
}

impl Posts for NoPosts {
    fn get(&self, _: PostRef, _: Filter) -> Result<Option<Post>, PostError> {
        Ok(None)
    }
    fn field(&self, _: &str, _: PostRef, _: Filter) -> Result<PhpValue, PostError> {
        unavailable()
    }
    fn status(&self, _: PostRef) -> Result<Option<PostStatusName>, PostError> {
        Ok(None)
    }
    fn post_type(&self, _: PostRef) -> Result<Option<PostTypeName>, PostError> {
        Ok(None)
    }
    fn mime_type(&self, _: PostRef) -> Result<Option<MimeType>, PostError> {
        Ok(None)
    }
    fn ancestors(&self, _: PostRef) -> Result<Vec<PostId>, PostError> {
        Ok(Vec::new())
    }
    fn parent_id(&self, _: PostRef) -> Result<Option<PostId>, PostError> {
        Ok(None)
    }
    fn page_by_path(&self, _: &str, _: &PostTypeArg) -> Result<Option<Post>, PostError> {
        Ok(None)
    }
    fn page_uri(&self, _: PostRef) -> Result<Option<Vec<u8>>, PostError> {
        Ok(None)
    }
    fn all_page_ids(&self) -> Result<Vec<PostId>, PostError> {
        Ok(Vec::new())
    }
    fn count_posts(&self, _: &PostTypeName, _: &str) -> Result<PhpValue, PostError> {
        unavailable()
    }
    fn count_attachments(&self, _: Option<&MimeFilter>) -> Result<PhpValue, PostError> {
        unavailable()
    }
    fn last_post_date(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unavailable()
    }
    fn last_post_modified(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unavailable()
    }
    fn available_mime_types(&self, _: &PostTypeName) -> Result<Vec<MimeType>, PostError> {
        Ok(Vec::new())
    }
    fn update_cache(&self, _: &[Post]) -> Result<(), PostError> {
        Ok(())
    }
    fn clean_cache(&self, _: PostId) -> Result<(), PostError> {
        Ok(())
    }
    fn prime_caches(&self, _: &[PostId], _: bool, _: bool) -> Result<(), PostError> {
        Ok(())
    }
    fn prime_parent_caches(&self, _: &[PostId]) -> Result<(), PostError> {
        Ok(())
    }
}

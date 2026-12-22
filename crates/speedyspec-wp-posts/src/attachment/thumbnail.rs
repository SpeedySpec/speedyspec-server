//! Post thumbnails and the attachment cache on [`PostsApi`]: `set_post_thumbnail()`, `delete_post_thumbnail()` and
//! `clean_attachment_cache()` (post.php, 7.2-RC2).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_int;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{PostError, PostId, PostRef};

use crate::PostsApi;

const THUMBNAIL_ID: &[u8] = b"_thumbnail_id";

impl PostsApi {
    /// `set_post_thumbnail( $post, $thumbnail_id )`: with a post, a non-zero `absint( $thumbnail_id )` and a post of
    /// that id, `update_post_meta( $post->ID, '_thumbnail_id', $thumbnail_id )` when `wp_get_attachment_image()`
    /// answers something for it, else `delete_post_meta( $post->ID, '_thumbnail_id' )`; `false` otherwise.
    pub fn set_post_thumbnail(
        &self,
        post: Option<PostRef>,
        thumbnail_id: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        let Some(post) = post.map(|p| self.get_post(p)).transpose()?.flatten() else {
            return Ok(PhpValue::Bool(false));
        };
        let thumbnail = to_php_int(thumbnail_id).unsigned_abs();
        if thumbnail == 0 || self.get_post(PostRef::Id(PostId(thumbnail)))?.is_none() {
            return Ok(PhpValue::Bool(false));
        }
        let thumbnail = i64::try_from(thumbnail).unwrap_or(i64::MAX);
        let id = PhpValue::Int(i64::try_from(post.id.0).unwrap_or(i64::MAX));
        if self
            .d
            .uploads
            .attachment_image(thumbnail, &PhpValue::Str(b"thumbnail".to_vec()))?
        {
            self.update_post_meta_of(&id, &post, THUMBNAIL_ID, PhpValue::Int(thumbnail))
        } else {
            self.delete_post_meta_of(&id, &post, THUMBNAIL_ID)
        }
    }

    /// `delete_post_thumbnail( $post )`: `delete_post_meta( $post->ID, '_thumbnail_id' )`, `false` with no post.
    pub fn delete_post_thumbnail(&self, post: Option<PostRef>) -> Result<bool, PostError> {
        let Some(post) = post.map(|p| self.get_post(p)).transpose()?.flatten() else {
            return Ok(false);
        };
        let id = PhpValue::Int(i64::try_from(post.id.0).unwrap_or(i64::MAX));
        Ok(matches!(
            self.delete_post_meta_of(&id, &post, THUMBNAIL_ID)?,
            PhpValue::Bool(true)
        ))
    }

    /// `clean_attachment_cache( $id, $clean_terms )`: nothing while cache invalidation is suspended; else the
    /// `posts` and `post_meta` entries of `(int) $id`, its term cache when asked, and `clean_attachment_cache`.
    pub fn clean_attachment_cache(
        &self,
        id: &PhpValue,
        clean_terms: bool,
    ) -> Result<(), PostError> {
        if self.d.invalidation.suspended() {
            return Ok(());
        }
        let id = to_php_int(id);
        self.cache_delete(&HookValue::Int(id), "posts")?;
        self.cache_delete(&HookValue::Int(id), "post_meta")?;
        if clean_terms {
            let ids = u64::try_from(id)
                .map(|i| vec![PostId(i)])
                .unwrap_or_default();
            self.d.terms.clean_object_term_cache(&ids, "attachment")?;
        }
        self.action("clean_attachment_cache", || vec![HookValue::Int(id)])
    }
}

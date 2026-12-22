//! The attachment file and metadata use cases on [`PostsApi`]: `get_attached_file()`, `update_attached_file()`,
//! `_wp_relative_upload_path()`, `wp_get_attachment_metadata()`, `wp_update_attachment_metadata()`,
//! `wp_get_attachment_caption()`, `wp_get_edit_root_attachment_id()` and `_wp_delete_edit_root_attachment_id()`
//! (post.php, 7.2-RC2). Each is WordPress's steps in WordPress's order (Composed Method), over the metadata API, the
//! hooks and the uploads port.

use speedyspec_php_serialize::semantics::{to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_meta_contracts::{MetaKey, ObjectId, UpdateOutcome};
use speedyspec_wp_posts_contracts::{Post, PostError, PostId, PostRef};

use super::files::{edit_root, is_relative_path, join_upload_dir, relative_upload_path};
use crate::hook::hv;
use crate::read::{is_numeric, meta_error};
use crate::{PostsApi, is_post_revision};

const ATTACHED_FILE: &[u8] = b"_wp_attached_file";
const METADATA: &[u8] = b"_wp_attachment_metadata";
const EDIT_ROOT: &[u8] = b"_wp_attachment_edit_root_id";

/// The object id `get_metadata()` and the meta writers read from `$object_id`: `absint()` of it when it is numeric,
/// `None` (they return `false`) when it is not numeric or is 0.
fn meta_object(id: &PhpValue) -> Option<u64> {
    if !is_numeric(id) {
        return None;
    }
    let object = to_php_int(id).unsigned_abs();
    (object > 0).then_some(object)
}

/// `get_post( (int) $id )`'s argument: 0 is the global post.
fn post_ref(id: i64) -> Option<PostRef> {
    match u64::try_from(id) {
        Ok(0) => Some(PostRef::Current),
        Ok(id) => Some(PostRef::Id(PostId(id))),
        Err(_) => None,
    }
}

fn key(bytes: &[u8]) -> MetaKey {
    MetaKey::new(bytes.to_vec())
}

fn is_non_empty_array(value: &PhpValue) -> bool {
    matches!(value, PhpValue::Array(items) if !items.is_empty())
}

impl PostsApi {
    pub(super) fn read_get_post(&self, id: i64) -> Result<Option<Post>, PostError> {
        match post_ref(id) {
            Some(r) => self.get_post(r),
            None => Ok(None),
        }
    }

    /// `get_post_meta( $id, $key, true )`.
    pub(super) fn single_post_meta(
        &self,
        id: &PhpValue,
        meta: &[u8],
    ) -> Result<PhpValue, PostError> {
        let Some(object) = meta_object(id) else {
            return Ok(PhpValue::Bool(false));
        };
        self.d
            .metadata
            .get(&Self::post_meta(), ObjectId(object), Some(&key(meta)), true)
            .map_err(meta_error)
    }

    /// The object `update_post_meta( $id, … )` and `delete_post_meta( $id, … )` write to: the parent of a
    /// revision (`wp_is_post_revision()`), else `$id` as the meta writers read it.
    fn post_meta_target(id: &PhpValue, post: &Post) -> Option<u64> {
        match is_post_revision(post) {
            Some(PostId(parent)) if parent > 0 => Some(parent),
            _ => meta_object(id),
        }
    }

    /// `update_post_meta( $id, $key, $value )` on a loaded post: the new meta id, `true`, or `false`.
    pub(super) fn update_post_meta_of(
        &self,
        id: &PhpValue,
        post: &Post,
        meta: &[u8],
        value: PhpValue,
    ) -> Result<PhpValue, PostError> {
        let Some(object) = Self::post_meta_target(id, post) else {
            return Ok(PhpValue::Bool(false));
        };
        let outcome = self
            .d
            .metadata
            .update(
                &Self::post_meta(),
                ObjectId(object),
                &key(meta),
                value,
                None,
            )
            .map_err(meta_error)?;
        Ok(match outcome {
            UpdateOutcome::Added(mid) => PhpValue::Int(i64::try_from(mid.0).unwrap_or(i64::MAX)),
            UpdateOutcome::Updated => PhpValue::Bool(true),
            UpdateOutcome::Unchanged | UpdateOutcome::Failed => PhpValue::Bool(false),
        })
    }

    /// `delete_post_meta( $id, $key )` on a loaded post.
    pub(super) fn delete_post_meta_of(
        &self,
        id: &PhpValue,
        post: &Post,
        meta: &[u8],
    ) -> Result<PhpValue, PostError> {
        let Some(object) = Self::post_meta_target(id, post) else {
            return Ok(PhpValue::Bool(false));
        };
        let deleted = self
            .d
            .metadata
            .delete(
                &Self::post_meta(),
                ObjectId(object),
                &key(meta),
                None,
                false,
            )
            .map_err(meta_error)?;
        Ok(PhpValue::Bool(deleted))
    }

    /// `get_attached_file( $attachment_id, $unfiltered )`: the `_wp_attached_file` meta, joined to the uploads
    /// `basedir` when it is relative and `wp_get_upload_dir()` reports no error, then the `get_attached_file` filter
    /// unless `$unfiltered`. A missing meta is `''`, as `get_post_meta()` gives it.
    pub fn get_attached_file(
        &self,
        attachment_id: &PhpValue,
        unfiltered: bool,
    ) -> Result<PhpValue, PostError> {
        let mut file = self.single_post_meta(attachment_id, ATTACHED_FILE)?;
        if !speedyspec_php_serialize::semantics::is_empty(&file) {
            let bytes = to_php_string(&file);
            if is_relative_path(&bytes) {
                let uploads = self.d.uploads.upload_dir()?;
                if !uploads.error {
                    file = PhpValue::Str(join_upload_dir(&uploads.basedir, &bytes));
                }
            }
        }
        if unfiltered {
            return Ok(file);
        }
        self.filter("get_attached_file", file, || vec![hv(attachment_id)])
    }

    /// `_wp_relative_upload_path( $path )`: `$path` with the uploads `basedir` removed when it starts with it, then
    /// the `_wp_relative_upload_path` filter with the original path.
    pub fn wp_relative_upload_path(&self, path: &PhpValue) -> Result<PhpValue, PostError> {
        let uploads = self.d.uploads.upload_dir()?;
        let bytes = to_php_string(path);
        let new_path = if bytes.starts_with(&uploads.basedir) {
            PhpValue::Str(relative_upload_path(&bytes, &uploads.basedir))
        } else {
            path.clone()
        };
        self.filter("_wp_relative_upload_path", new_path, || vec![hv(path)])
    }

    /// `update_attached_file( $attachment_id, $file )`: `false` with no post; else the `update_attached_file` filter,
    /// the path made relative, and the meta updated (or deleted when the path is empty).
    pub fn update_attached_file(
        &self,
        post: Option<PostRef>,
        attachment_id: &PhpValue,
        file: PhpValue,
    ) -> Result<PhpValue, PostError> {
        let Some(loaded) = post.map(|p| self.get_post(p)).transpose()?.flatten() else {
            return Ok(PhpValue::Bool(false));
        };
        let file = self.filter("update_attached_file", file, || vec![hv(attachment_id)])?;
        let file = self.wp_relative_upload_path(&file)?;
        if speedyspec_php_serialize::semantics::is_empty(&file) {
            self.delete_post_meta_of(attachment_id, &loaded, ATTACHED_FILE)
        } else {
            self.update_post_meta_of(attachment_id, &loaded, ATTACHED_FILE, file)
        }
    }

    /// `wp_get_attachment_metadata( $attachment_id, $unfiltered )`: `(int)` id, the global post's for 0; `false`
    /// unless the meta is a non-empty array; else the `wp_get_attachment_metadata` filter, `false` unless it answers
    /// an array, and a `sizes` entry that is no array emptied.
    pub fn wp_get_attachment_metadata(
        &self,
        attachment_id: &PhpValue,
        unfiltered: bool,
    ) -> Result<PhpValue, PostError> {
        let mut id = to_php_int(attachment_id);
        if id == 0 {
            let Some(post) = self.get_post(PostRef::Current)? else {
                return Ok(PhpValue::Bool(false));
            };
            id = crate::read::int(post.id.0);
        }
        let data = self.single_post_meta(&PhpValue::Int(id), METADATA)?;
        if !is_non_empty_array(&data) {
            return Ok(PhpValue::Bool(false));
        }
        if unfiltered {
            return Ok(data);
        }
        let data = self.filter("wp_get_attachment_metadata", data, || {
            vec![hv(&PhpValue::Int(id))]
        })?;
        let PhpValue::Array(mut items) = data else {
            return Ok(PhpValue::Bool(false));
        };
        let sizes = PhpKey::Str(b"sizes".to_vec());
        if let Some((_, value)) = items.iter_mut().find(|(k, _)| *k == sizes)
            && !matches!(value, PhpValue::Array(_))
        {
            *value = PhpValue::Array(Vec::new());
        }
        Ok(PhpValue::Array(items))
    }

    /// `wp_update_attachment_metadata( $attachment_id, $data )`: `false` with no post (`(int)` id, the global post's
    /// for 0); else the `wp_update_attachment_metadata` filter, then the meta updated (or deleted when empty).
    pub fn wp_update_attachment_metadata(
        &self,
        attachment_id: &PhpValue,
        data: PhpValue,
    ) -> Result<PhpValue, PostError> {
        let Some(post) = self.read_get_post(to_php_int(attachment_id))? else {
            return Ok(PhpValue::Bool(false));
        };
        let id = PhpValue::Int(crate::read::int(post.id.0));
        let data = self.filter("wp_update_attachment_metadata", data, || vec![hv(&id)])?;
        if speedyspec_php_serialize::semantics::is_empty(&data) {
            self.delete_post_meta_of(&id, &post, METADATA)
        } else {
            self.update_post_meta_of(&id, &post, METADATA, data)
        }
    }

    /// `wp_get_attachment_caption( $post_id )`: `false` unless the post (`(int)` id, the global post for 0) is an
    /// attachment; else its excerpt through the `wp_get_attachment_caption` filter.
    pub fn wp_get_attachment_caption(&self, post_id: &PhpValue) -> Result<PhpValue, PostError> {
        let Some(post) = self.read_get_post(to_php_int(post_id))? else {
            return Ok(PhpValue::Bool(false));
        };
        if post.post_type.as_str() != "attachment" {
            return Ok(PhpValue::Bool(false));
        }
        let id = PhpValue::Int(crate::read::int(post.id.0));
        self.filter(
            "wp_get_attachment_caption",
            PhpValue::Str(post.excerpt.clone()),
            || vec![hv(&id)],
        )
    }

    /// `wp_get_edit_root_attachment_id( $attachment_id )`.
    pub fn wp_get_edit_root_attachment_id(
        &self,
        attachment_id: &PhpValue,
    ) -> Result<i64, PostError> {
        let root = to_php_int(&self.single_post_meta(attachment_id, EDIT_ROOT)?);
        Ok(edit_root(root, to_php_int(attachment_id)))
    }

    /// `_wp_delete_edit_root_attachment_id( $post_id )`: every `_wp_attachment_edit_root_id` row naming the post,
    /// on any post, deleted (`delete_metadata( 'post', 0, …, $post_id, true )`); nothing for an id below 1.
    pub fn wp_delete_edit_root_attachment_id(&self, post_id: &PhpValue) -> Result<(), PostError> {
        let id = to_php_int(post_id);
        if id <= 0 {
            return Ok(());
        }
        self.d
            .metadata
            .delete(
                &Self::post_meta(),
                ObjectId(0),
                &key(EDIT_ROOT),
                Some(PhpValue::Int(id)),
                true,
            )
            .map_err(meta_error)?;
        Ok(())
    }
}

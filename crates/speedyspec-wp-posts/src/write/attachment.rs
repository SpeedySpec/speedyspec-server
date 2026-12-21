//! Inserting and deleting attachments on [`PostWritesApi`]: `wp_insert_attachment()`, `wp_delete_attachment()` and
//! `wp_delete_attachment_files()` (post.php, 7.2-RC2), each as WordPress's steps in WordPress's order (Composed
//! Method), the files last, once the row is gone.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_posts_contracts::{
    PostArg, PostError, PostId, PostObject, PostRef, PostReturn, WriteResult,
};

use crate::attachment::{php_dirname, replace_all, wp_basename};
use crate::write::api::{PostWritesApi, post_id, written};
use crate::write::php::{key, s, wp_parse_args};

/// The keys of an attachment's metadata naming a companion file beside it: deleted from its directory when
/// they are non-empty strings.
const COMPANIONS: [&str; 3] = ["source_image", "animated_video", "animated_video_poster"];

fn entry<'a>(value: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match value {
        PhpValue::Array(items) => items.iter().find(|(k, _)| *k == key(name)).map(|(_, v)| v),
        _ => None,
    }
}

/// `$meta[ $name ]` as a string, `''` where it is unset or `$meta` is not an array.
fn string_at(value: &PhpValue, name: &str) -> Vec<u8> {
    entry(value, name).map(to_php_string).unwrap_or_default()
}

fn post_meta() -> MetaType {
    MetaType::new("post").expect("post is a meta type")
}

impl PostWritesApi {
    /// `wp_insert_attachment( $args, $file, $parent_post_id, $wp_error, $fire_after_hooks )`: `wp_parse_args()` over
    /// `file` and a `post_parent` of 0, the non-empty parent argument over that, `post_type` `attachment`, then
    /// [`PostWritesApi::wp_insert_post`].
    pub fn wp_insert_attachment(
        &self,
        args: PhpValue,
        file: PhpValue,
        parent: &PhpValue,
        wp_error: bool,
        fire_after_hooks: bool,
    ) -> Result<WriteResult, PostError> {
        let defaults = vec![(key("file"), file), (key("post_parent"), PhpValue::Int(0))];
        let mut data = wp_parse_args(args, defaults, |parsed| {
            self.filter("wp_parse_str", parsed, Vec::new)
        })?;
        if !is_empty(parent) {
            set(&mut data, "post_parent", parent.clone());
        }
        set(&mut data, "post_type", s("attachment"));
        self.wp_insert_post(PhpValue::Array(data), wp_error, fire_after_hooks)
    }

    /// `wp_delete_attachment( $post_id, $force_delete )`; `id` is the argument `%d` reads.
    ///
    /// - No row is `null`, a row that is not an attachment `false`, nothing run.
    /// - Not forced, with `EMPTY_TRASH_DAYS` and `MEDIA_TRASH`, an attachment not in the trash goes to
    ///   [`PostWritesApi::wp_trash_post`].
    /// - Otherwise `pre_delete_attachment` may answer instead; then the trash meta, the metadata, backup sizes and
    ///   file read before anything goes, `clean_dirsize_cache()` on a multisite, `delete_attachment`, the terms,
    ///   every `_thumbnail_id` naming it, the comments, every meta row, `delete_post`, the row (`false` when
    ///   nothing was deleted), `deleted_post`, the files ([`PostWritesApi::wp_delete_attachment_files`]) and
    ///   `clean_post_cache()`.
    ///
    /// The answer is the post as it was read, with the handle its hooks received.
    pub fn wp_delete_attachment(&self, id: i64, force: bool) -> Result<PostReturn, PostError> {
        let Some(row) = u64::try_from(id)
            .ok()
            .map(|i| self.repository().raw_row(PostId(i)))
            .transpose()?
            .flatten()
        else {
            return Ok(PostReturn::Value(PhpValue::Null));
        };
        let object = PostObject::new(row);
        let pid = object.post.id;
        if object.post.post_type.as_str() != "attachment" {
            return Ok(PostReturn::Value(PhpValue::Bool(false)));
        }
        if !force
            && self.trash_enabled()?
            && self.media_trash()?
            && object.post.status.as_str() != "trash"
        {
            return self.wp_trash_post(PostArg::Ref(PostRef::Id(pid)));
        }

        let handle = self.d.objects.handle(&object)?;
        let check = self.filter("pre_delete_attachment", PhpValue::Null, || {
            vec![handle.clone(), HookValue::Bool(force)]
        })?;
        if !matches!(check, PhpValue::Null) {
            return Ok(PostReturn::Value(check));
        }

        // `delete_post_meta()` first asks `wp_is_post_revision( $post_id )`, which reads the post through
        // `get_post()` (and caches it): the meta goes to a revision's parent.
        let target = self
            .d
            .posts
            .wp_is_post_revision(PostRef::Id(pid))?
            .unwrap_or(pid);
        self.delete_meta(target, b"_wp_trash_meta_status")?;
        let target = self
            .d
            .posts
            .wp_is_post_revision(PostRef::Id(pid))?
            .unwrap_or(pid);
        self.delete_meta(target, b"_wp_trash_meta_time")?;

        let posts = &self.d.posts;
        let id_value = PhpValue::Int(id);
        let meta = posts.wp_get_attachment_metadata(&id_value, false)?;
        let backup_sizes = self.get_meta(pid, b"_wp_attachment_backup_sizes", true)?;
        let file = posts.get_attached_file(&id_value, false)?;
        if posts.deps().site.is_multisite()? && matches!(&file, PhpValue::Str(f) if filled(f)) {
            self.d
                .posts
                .deps()
                .uploads
                .clean_dirsize_cache(&to_php_string(&file))?;
        }

        let id_and_post = || vec![HookValue::Int(id), handle.clone()];
        self.action("delete_attachment", id_and_post)?;

        let taxonomy = &self.d.taxonomy;
        taxonomy.delete_object_term_relationships(pid, &["category".into(), "post_tag".into()])?;
        let post_type = self.current_post(&handle, &object)?.post_type;
        taxonomy.delete_object_term_relationships(pid, &taxonomy.object_taxonomies(&post_type)?)?;

        posts
            .deps()
            .metadata
            .delete(
                &post_meta(),
                ObjectId(0),
                &MetaKey::new(b"_thumbnail_id".to_vec()),
                Some(id_value.clone()),
                true,
            )
            .map_err(crate::read::meta_error)?;

        self.d.comments.defer_counting(true)?;
        self.d.comments.delete_post_comments(pid)?;
        self.d.comments.defer_counting(false)?;

        for mid in self.post_meta_ids(pid)? {
            self.delete_meta_by_mid(mid)?;
        }

        self.action("delete_post", id_and_post)?;
        let deleted = written(|| self.repository().remove(pid))?;
        if !deleted.is_some_and(|rows| rows > 0) {
            return Ok(PostReturn::Value(PhpValue::Bool(false)));
        }
        self.action("deleted_post", id_and_post)?;

        self.wp_delete_attachment_files(id, &meta, &backup_sizes, &file)?;

        self.clean_post_cache_of(&handle, &object)?;
        Ok(PostReturn::Post(Box::new(PostObject::with_handle(
            object.post,
            handle,
        ))))
    }

    /// `MEDIA_TRASH`; undefined reads as `false`, as default-constants.php defines it.
    fn media_trash(&self) -> Result<bool, PostError> {
        Ok(self
            .d
            .runtime
            .constant("MEDIA_TRASH")?
            .is_some_and(|value| !is_empty(&value)))
    }

    /// `wp_delete_attachment_files( $post_id, $meta, $backup_sizes, $file )`: the thumbnail no other attachment's
    /// metadata names, each intermediate size, the original image, the source image and the animated-GIF companions
    /// beside the file, each backup size beside `$meta['file']`, then the file itself, each through
    /// `wp_delete_file_from_directory()` under the uploads `basedir`. `false` when any of them was not deleted.
    pub fn wp_delete_attachment_files(
        &self,
        id: i64,
        meta: &PhpValue,
        backup_sizes: &PhpValue,
        file: &PhpValue,
    ) -> Result<bool, PostError> {
        let uploads = &self.d.posts.deps().uploads;
        let basedir = uploads.upload_dir()?.basedir;
        let file = to_php_string(file);
        let base = wp_basename(&file);
        let beside = |name: &[u8]| replace_all(&file, &base, name);
        let file_dir = || uploads.path_join(&basedir, &php_dirname(&file));
        let mut deleted = true;
        let mut delete = |target: &[u8], dir: &[u8]| -> Result<(), PostError> {
            if !uploads.delete_file_from_directory(target, dir)? {
                deleted = false;
            }
            Ok(())
        };

        let thumb = string_at(meta, "thumb");
        if entry(meta, "thumb").is_some_and(|t| !is_empty(t))
            && !uploads.thumbnail_shared(&thumb, post_id(id))?
        {
            let thumbfile = beside(&thumb);
            if filled(&thumbfile) {
                let thumbfile = uploads.path_join(&basedir, &thumbfile)?;
                delete(&thumbfile, &file_dir()?)?;
            }
        }

        let mut intermediate_dir: Option<Vec<u8>> = None;
        if let Some(PhpValue::Array(sizes)) = entry(meta, "sizes") {
            let dir = file_dir()?;
            for (_, size) in sizes {
                let intermediate = beside(&string_at(size, "file"));
                if filled(&intermediate) {
                    delete(&uploads.path_join(&basedir, &intermediate)?, &dir)?;
                }
            }
            intermediate_dir = Some(dir);
        }

        let mut companions: Vec<Vec<u8>> = Vec::new();
        if entry(meta, "original_image").is_some_and(|v| !is_empty(v)) {
            companions.push(string_at(meta, "original_image"));
        }
        for name in COMPANIONS {
            // `! empty( $meta[ $key ] ) && is_string( … )`: "0" is empty too.
            if let Some(PhpValue::Str(companion)) = entry(meta, name)
                && filled(companion)
            {
                companions.push(companion.clone());
            }
        }
        for companion in companions {
            let dir = match &intermediate_dir {
                Some(dir) if filled(dir) => dir.clone(),
                _ => {
                    let dir = file_dir()?;
                    intermediate_dir = Some(dir.clone());
                    dir
                }
            };
            let target = beside(&companion);
            if filled(&target) {
                delete(&uploads.path_join(&basedir, &target)?, &dir)?;
            }
        }

        if let PhpValue::Array(sizes) = backup_sizes {
            let meta_dir = php_dirname(&string_at(meta, "file"));
            let del_dir = uploads.path_join(&basedir, &meta_dir)?;
            for (_, size) in sizes {
                let del_file = uploads.path_join(&meta_dir, &string_at(size, "file"))?;
                if filled(&del_file) {
                    delete(&uploads.path_join(&basedir, &del_file)?, &del_dir)?;
                }
            }
        }

        delete(&file, &basedir)?;
        Ok(deleted)
    }
}

/// `$array[ $name ] = $value`: in place, or appended.
fn set(items: &mut Vec<(PhpKey, PhpValue)>, name: &str, value: PhpValue) {
    match items.iter_mut().find(|(k, _)| *k == key(name)) {
        Some((_, v)) => *v = value,
        None => items.push((key(name), value)),
    }
}

/// PHP's `! empty( $string )`: neither `''` nor `"0"`.
fn filled(text: &[u8]) -> bool {
    !is_empty(&PhpValue::Str(text.to_vec()))
}

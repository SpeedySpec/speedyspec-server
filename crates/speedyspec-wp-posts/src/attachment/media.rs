//! The attachment URL, type and icon use cases on [`PostsApi`]: `wp_get_attachment_url()`,
//! `wp_get_attachment_thumb_url()`, `wp_attachment_is()`, `wp_attachment_is_image()`, `wp_get_original_image_path()`,
//! `wp_get_original_image_url()`, `is_local_attachment()` and `wp_mime_type_icon()` (post.php, 7.2-RC2), each as
//! WordPress's steps in WordPress's order (Composed Method).

use speedyspec_php_serialize::semantics::{is_empty, to_array_key, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{PostError, PostId, PostRef};

use super::paths::{
    attachment_relative_path, icon_extension, icon_name, php_dirname, replace_all, trailingslashit,
    wp_basename,
};
use crate::PostsApi;
use crate::hook::hv;
use crate::read::{int, is_numeric};

/// The extensions `wp_attachment_is( 'image' )` accepts for an `import` attachment.
const IMAGE_EXTS: &[&[u8]] = &[
    b"jpg", b"jpeg", b"jpe", b"gif", b"png", b"webp", b"avif", b"heic",
];
/// The icon formats `wp_mime_type_icon()` lists.
const ICON_EXTS: &[&[u8]] = &[b".svg", b".png", b".gif", b".jpg"];

fn s(bytes: impl Into<Vec<u8>>) -> PhpValue {
    PhpValue::Str(bytes.into())
}

fn falsy(value: &PhpValue) -> bool {
    is_empty(value)
}

/// `in_array( $needle, $list, true )` for a string needle.
fn in_list(needle: &[u8], list: &PhpValue) -> bool {
    match list {
        PhpValue::Array(items) => items
            .iter()
            .any(|(_, v)| matches!(v, PhpValue::Str(b) if b == needle)),
        _ => false,
    }
}

/// `$array[ $key ]` for a string key, as PHP makes an array key of it.
fn entry<'a>(items: &'a [(PhpKey, PhpValue)], key: &[u8]) -> Option<&'a PhpValue> {
    let key = to_array_key(&s(key.to_vec()))?;
    items.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// `$image_meta['original_image']` of what `wp_get_attachment_metadata()` answered, when not empty.
fn original_image(meta: &PhpValue) -> Option<Vec<u8>> {
    match meta {
        PhpValue::Array(items) => entry(items, b"original_image")
            .filter(|v| !falsy(v))
            .map(to_php_string),
        _ => None,
    }
}

impl PostsApi {
    /// `wp_get_attachment_url( $attachment_id )`.
    pub fn wp_get_attachment_url(&self, attachment_id: &PhpValue) -> Result<PhpValue, PostError> {
        let Some(post) = self.read_get_post(to_php_int(attachment_id))? else {
            return Ok(PhpValue::Bool(false));
        };
        if post.post_type.as_str() != "attachment" {
            return Ok(PhpValue::Bool(false));
        }
        let id = PhpValue::Int(int(post.id.0));
        let mut url = Vec::new();
        let file = self.single_post_meta(&id, b"_wp_attached_file")?;
        if !falsy(&file) {
            let uploads = self.d.uploads.upload_dir()?;
            if !uploads.error {
                let file = to_php_string(&file);
                url = if file.starts_with(&uploads.basedir) {
                    replace_all(&file, &uploads.basedir, &uploads.baseurl)
                } else if file.windows(18).any(|w| w == b"wp-content/uploads") {
                    let mut dir = uploads.baseurl.clone();
                    dir.push(b'/');
                    dir.extend(attachment_relative_path(&file));
                    let mut url = trailingslashit(&dir);
                    url.extend(wp_basename(&file));
                    url
                } else {
                    let mut url = uploads.baseurl.clone();
                    url.push(b'/');
                    url.extend_from_slice(&file);
                    url
                };
            }
        }
        let mut url = s(url);
        if falsy(&url) {
            url = self.d.site.the_guid(post.id)?;
        }
        let site = &self.d.site;
        if site.is_ssl()?
            && !site.is_admin()?
            && site.pagenow()?.as_deref() != Some(b"wp-login.php")
        {
            url = site.set_url_scheme(&url)?;
        }
        let url = self.filter("wp_get_attachment_url", url, || vec![hv(&id)])?;
        Ok(if falsy(&url) {
            PhpValue::Bool(false)
        } else {
            url
        })
    }

    /// `wp_get_attachment_thumb_url( $post_id )`: `wp_get_attachment_image_url( (int) $post_id, 'thumbnail' )`,
    /// `false` when empty, else through the `wp_get_attachment_thumb_url` filter.
    pub fn wp_get_attachment_thumb_url(&self, post_id: &PhpValue) -> Result<PhpValue, PostError> {
        let id = to_php_int(post_id);
        let url = self
            .d
            .uploads
            .attachment_image_url(id, &s(&b"thumbnail"[..]))?;
        if falsy(&url) {
            return Ok(PhpValue::Bool(false));
        }
        self.filter("wp_get_attachment_thumb_url", url, || {
            vec![hv(&PhpValue::Int(id))]
        })
    }

    /// `wp_attachment_is( $type, $post )`.
    pub fn wp_attachment_is(
        &self,
        kind: &PhpValue,
        post: Option<PostRef>,
    ) -> Result<bool, PostError> {
        let Some(post) = post.map(|p| self.get_post(p)).transpose()?.flatten() else {
            return Ok(false);
        };
        let file = self.get_attached_file(&PhpValue::Int(int(post.id.0)), false)?;
        if falsy(&file) {
            return Ok(false);
        }
        let kind_bytes = to_php_string(kind);
        let mut prefix = kind_bytes.clone();
        prefix.push(b'/');
        if post.mime_type.as_bytes().starts_with(&prefix) {
            return Ok(true);
        }
        let Some(ext) = self
            .d
            .uploads
            .file_extension(&to_php_string(&file))?
            .filter(|e| !e.is_empty())
        else {
            return Ok(false);
        };
        let same = matches!(kind, PhpValue::Str(k) if *k == ext);
        if post.mime_type.as_bytes() != b"import" {
            return Ok(same);
        }
        Ok(match kind_bytes.as_slice() {
            b"image" if matches!(kind, PhpValue::Str(_)) => IMAGE_EXTS.contains(&ext.as_slice()),
            b"audio" if matches!(kind, PhpValue::Str(_)) => {
                in_list(&ext, &self.d.uploads.audio_extensions()?)
            }
            b"video" if matches!(kind, PhpValue::Str(_)) => {
                in_list(&ext, &self.d.uploads.video_extensions()?)
            }
            _ => same,
        })
    }

    /// `wp_get_original_image_path( $attachment_id, $unfiltered )`.
    pub fn wp_get_original_image_path(
        &self,
        post: Option<PostRef>,
        attachment_id: &PhpValue,
        unfiltered: bool,
    ) -> Result<PhpValue, PostError> {
        if !self.wp_attachment_is(&s(&b"image"[..]), post)? {
            return Ok(PhpValue::Bool(false));
        }
        let meta = self.wp_get_attachment_metadata(attachment_id, false)?;
        let file = self.get_attached_file(attachment_id, unfiltered)?;
        let original = match original_image(&meta) {
            None => file,
            Some(name) => s(self
                .d
                .uploads
                .path_join(&php_dirname(&to_php_string(&file)), &name)?),
        };
        self.filter("wp_get_original_image_path", original, || {
            vec![hv(attachment_id)]
        })
    }

    /// `wp_get_original_image_url( $attachment_id )`.
    pub fn wp_get_original_image_url(
        &self,
        post: Option<PostRef>,
        attachment_id: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        if !self.wp_attachment_is(&s(&b"image"[..]), post)? {
            return Ok(PhpValue::Bool(false));
        }
        let url = self.wp_get_attachment_url(attachment_id)?;
        if falsy(&url) {
            return Ok(PhpValue::Bool(false));
        }
        let meta = self.wp_get_attachment_metadata(attachment_id, false)?;
        let original = match original_image(&meta) {
            None => url,
            Some(name) => s(self
                .d
                .uploads
                .path_join(&php_dirname(&to_php_string(&url)), &name)?),
        };
        self.filter("wp_get_original_image_url", original, || {
            vec![hv(attachment_id)]
        })
    }

    /// `is_local_attachment( $url )`.
    pub fn is_local_attachment(&self, url: &PhpValue) -> Result<bool, PostError> {
        let url = to_php_string(url);
        let contains =
            |needle: &[u8]| needle.is_empty() || url.windows(needle.len()).any(|w| w == needle);
        if !contains(&self.d.site.home_url(b"")?) {
            return Ok(false);
        }
        if contains(&self.d.site.home_url(b"/?attachment_id=")?) {
            return Ok(true);
        }
        let id = self.d.site.url_to_postid(&url)?;
        if id > 0
            && let Some(post) = self.get_post(PostRef::Id(PostId(id)))?
        {
            return Ok(post.post_type.as_str() == "attachment");
        }
        Ok(false)
    }

    /// `wp_ext2type( $ext )` over `wp_get_ext_types()`: the first group listing the lowercased extension.
    fn ext2type(&self, ext: &[u8]) -> Result<Option<PhpValue>, PostError> {
        let ext = ext.to_ascii_lowercase();
        let PhpValue::Array(groups) = self.d.mime_lists.ext_types()? else {
            return Ok(None);
        };
        Ok(groups
            .into_iter()
            .find(|(_, exts)| in_list(&ext, exts))
            .map(|(k, _)| match k {
                PhpKey::Int(n) => PhpValue::Int(n),
                PhpKey::Str(b) => PhpValue::Str(b),
            }))
    }

    /// The `icon_files` list `wp_mime_type_icon()` scans for: each directory of the `icon_dirs` filter's answer in
    /// turn, the subdirectories it meets appended, each `.svg`, `.png`, `.gif` or `.jpg` file kept as path to URI;
    /// the preferred format's only, unless the directories hold none of it.
    fn scan_icon_files(&self, preferred_ext: &[u8]) -> Result<Vec<(PhpKey, PhpValue)>, PostError> {
        let icons = &self.d.media_icons;
        let icon_dir = self.filter("icon_dir", s(icons.default_dir()), Vec::new)?;
        let icon_dir_uri = self.filter(
            "icon_dir_uri",
            s(self.d.site.includes_url(b"images/media")?),
            Vec::new,
        )?;
        let dirs = vec![(
            to_array_key(&icon_dir).unwrap_or(PhpKey::Str(Vec::new())),
            icon_dir_uri,
        )];
        let dirs = self.filter("icon_dirs", PhpValue::Array(dirs), Vec::new)?;
        let mut dirs: Vec<(Vec<u8>, Vec<u8>)> = match dirs {
            PhpValue::Array(items) => items
                .into_iter()
                .map(|(k, v)| (to_php_string(&key_value(k)), to_php_string(&v)))
                .collect(),
            _ => Vec::new(),
        };
        let mut icon_files: Vec<(PhpKey, PhpValue)> = Vec::new();
        let mut all_icons: Vec<(PhpKey, PhpValue)> = Vec::new();
        while !dirs.is_empty() {
            let (dir, uri) = dirs.remove(0);
            let Some(entries) = icons.list(&dir) else {
                continue;
            };
            for name in entries {
                let file = wp_basename(&name);
                if file.starts_with(b".") {
                    continue;
                }
                let tail = &file[file.len().saturating_sub(4)..];
                let ext = tail.to_ascii_lowercase();
                let path = [dir.as_slice(), b"/", file.as_slice()].concat();
                let url = [uri.as_slice(), b"/", file.as_slice()].concat();
                if !ICON_EXTS.contains(&ext.as_slice()) {
                    if icons.is_dir(&path) {
                        match dirs.iter_mut().find(|(d, _)| *d == path) {
                            Some((_, u)) => *u = url,
                            None => dirs.push((path, url)),
                        }
                    }
                    continue;
                }
                set_key(&mut all_icons, &path, s(url.clone()));
                if ext == preferred_ext {
                    set_key(&mut icon_files, &path, s(url));
                }
            }
        }
        Ok(if icon_files.is_empty() {
            all_icons
        } else {
            icon_files
        })
    }

    /// `wp_mime_type_icon( $mime, $preferred_ext )`.
    pub fn wp_mime_type_icon(
        &self,
        mime: &PhpValue,
        preferred_ext: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        let mut icon = PhpValue::Bool(false);
        let mut mime = mime.clone();
        let icon_key = |mime: &PhpValue| {
            HookValue::Str(
                String::from_utf8_lossy(&[&b"mime_type_icon_"[..], &to_php_string(mime)].concat())
                    .into_owned(),
            )
        };
        if !is_numeric(&mime)
            && let Some(cached @ PhpValue::Str(_)) = self.cache_get(&icon_key(&mime), "")?
        {
            icon = cached;
        }
        let preferred_ext = match preferred_ext {
            PhpValue::Str(ext) if !falsy(preferred_ext) && !ext.starts_with(b".") => {
                [&b"."[..], &ext.to_ascii_lowercase()].concat()
            }
            other => to_php_string(other),
        };
        let mut post_id = 0i64;
        if falsy(&icon) {
            let mut post_mimes: Vec<PhpValue> = Vec::new();
            if is_numeric(&mime) {
                match self.read_get_post(to_php_int(&mime))? {
                    Some(post) => {
                        post_id = int(post.id.0);
                        let file = self.get_attached_file(&PhpValue::Int(post_id), false)?;
                        let ext = icon_extension(&to_php_string(&file));
                        if !ext.is_empty() && ext != b"0" {
                            post_mimes.push(s(ext.clone()));
                            if let Some(ext_type) = self.ext2type(&ext)?.filter(|t| !falsy(t)) {
                                post_mimes.push(ext_type);
                            }
                        }
                        mime = s(post.mime_type.as_bytes().to_vec());
                    }
                    None => mime = PhpValue::Int(0),
                }
            } else {
                post_mimes.push(mime.clone());
            }
            let icon_files = match self.cache_get(&HookValue::Str("icon_files".into()), "")? {
                Some(PhpValue::Array(files)) => files,
                _ => {
                    let files = self.scan_icon_files(&preferred_ext)?;
                    self.cache_add(
                        &HookValue::Str("icon_files".into()),
                        &PhpValue::Array(files.clone()),
                        "",
                        600,
                    )?;
                    files
                }
            };
            let mut types: Vec<(PhpKey, PhpValue)> = Vec::new();
            for (file, uri) in &icon_files {
                let name = icon_name(&to_php_string(&key_value(file.clone())));
                if let Some(key) = to_array_key(&s(name)) {
                    match types.iter_mut().find(|(k, _)| *k == key) {
                        Some((_, v)) => *v = uri.clone(),
                        None => types.push((key, uri.clone())),
                    }
                }
            }
            if !falsy(&mime) {
                let m = to_php_string(&mime);
                let slash = m.iter().position(|b| *b == b'/');
                post_mimes.push(s(m[..slash.unwrap_or(0)].to_vec()));
                post_mimes.push(s(m[slash.map_or(1, |p| p + 1).min(m.len())..].to_vec()));
                post_mimes.push(s(replace_all(&m, b"/", b"_")));
            }
            let wild = PhpValue::Array(
                types
                    .iter()
                    .enumerate()
                    .map(|(i, (k, _))| (PhpKey::Int(i as i64), key_value(k.clone())))
                    .collect(),
            );
            let real = PhpValue::Array(
                post_mimes
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| (PhpKey::Int(i as i64), v))
                    .collect(),
            );
            let mut matches = match self.d.media_icons.match_mime_types(&wild, &real)? {
                PhpValue::Array(items) => items,
                _ => Vec::new(),
            };
            let default = PhpValue::Array(vec![(PhpKey::Int(0), s(&b"default"[..]))]);
            set_key(&mut matches, b"default", default);
            'matched: for (_, wilds) in &matches {
                let PhpValue::Array(wilds) = wilds else {
                    continue;
                };
                for (_, wild) in wilds {
                    let found = to_array_key(wild)
                        .and_then(|k| types.iter().find(|(t, _)| *t == k))
                        .map(|(_, v)| v);
                    let Some(type_icon @ PhpValue::Str(_)) = found else {
                        continue;
                    };
                    icon = type_icon.clone();
                    if !is_numeric(&mime) {
                        self.cache_add(&icon_key(&mime), &icon, "", 0)?;
                    }
                    break 'matched;
                }
            }
        }
        self.filter("wp_mime_type_icon", icon, || {
            vec![hv(&mime), hv(&PhpValue::Int(post_id))]
        })
    }
}

/// A PHP array key as the value `array_keys()` gives.
fn key_value(key: PhpKey) -> PhpValue {
    match key {
        PhpKey::Int(n) => PhpValue::Int(n),
        PhpKey::Str(b) => PhpValue::Str(b),
    }
}

/// `$array[ $key ] = $value` for a string key, as PHP makes an array key of it: in place, or appended.
fn set_key(items: &mut Vec<(PhpKey, PhpValue)>, key: &[u8], value: PhpValue) {
    let Some(key) = to_array_key(&s(key.to_vec())) else {
        return;
    };
    match items.iter_mut().find(|(k, _)| *k == key) {
        Some((_, v)) => *v = value,
        None => items.push((key, value)),
    }
}

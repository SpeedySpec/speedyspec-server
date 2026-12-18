//! `get_post()` (post.php 1146-1186), `WP_Post::get_instance()` (class-wp-post.php 279-306) and the readers beside
//! `get_post()`: `get_post_ancestors()`, `get_post_field()`, `get_post_mime_type()`, `get_post_status()`,
//! `get_post_type()` and `wp_get_post_parent_id()` (WordPress 7.2-RC2).

use speedyspec_php_serialize::semantics::{get, isset, to_php_int};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, ObjectId};
use speedyspec_wp_posts_contracts::{
    MimeType, Post, PostError, PostId, PostReader, PostRef, PostTypeName,
};

use crate::hook::{hv, pv};
use crate::read::api::{PostsApi, int, is_magic, is_str, meta_error, s, truthy};
use crate::{PostEntry, post_ancestors, sanitize_post_field_word, sanitize_post_properties};

/// A `WP_Post` as `get_post()` returns it with the `raw` filter: the entity, and the object's properties as PHP
/// holds them (hooks receive the object).
pub(crate) struct Loaded {
    pub post: Post,
    pub properties: Vec<(PhpKey, PhpValue)>,
}

impl Loaded {
    fn from_properties(properties: Vec<(PhpKey, PhpValue)>) -> Loaded {
        Loaded {
            post: PostEntry::from_properties(&properties),
            properties,
        }
    }

    /// The `WP_Post` object.
    pub fn object(&self) -> PhpValue {
        PostEntry::wp_post(self.properties.clone())
    }

    /// The `WP_Post` object, taking the properties.
    pub fn into_object(self) -> PhpValue {
        PostEntry::wp_post(self.properties)
    }

    /// `$post->ID` as PHP's int.
    pub fn id(&self) -> i64 {
        get(&self.properties, "ID").map_or(0, to_php_int)
    }
}

/// What `WP_Post::get_instance()` found: a plain raw `posts` entry ([`PostEntry::is_plain_raw`]) as the cache holds
/// it, another usable entry as the `WP_Post`'s properties, or the row it read.
enum Instance {
    Shared(HookValue),
    Cached(Vec<(PhpKey, PhpValue)>),
    Read(Box<Post>),
}

/// The `WP_Post` `get_post()` returns, as the PHP edge builds it (`GetPostObject`'s answer).
#[derive(Clone, Debug)]
pub enum PostObject {
    /// `new WP_Post( $entry )` over the `posts` entry the object cache holds, lent rather than copied: an entry
    /// [`PostEntry::is_plain_raw`] accepts, so the object's properties are the entry's own, in order.
    Entry(HookValue),
    /// The `WP_Post` object (a `PhpValue::Object` of class `WP_Post`).
    Object(PhpValue),
}

impl PostObject {
    /// The `WP_Post` object as a [`PhpValue`]: an entry is copied out of the cache.
    pub fn into_value(self) -> Result<PhpValue, PostError> {
        match self {
            PostObject::Object(object) => Ok(object),
            PostObject::Entry(entry) => Ok(match pv(&entry)? {
                PhpValue::Object { properties, .. } => PostEntry::wp_post(properties),
                other => other,
            }),
        }
    }
}

/// PHP 8's `is_numeric()`: an int, a float, or a numeric string (leading and trailing whitespace allowed).
pub(crate) fn is_numeric(value: &PhpValue) -> bool {
    match value {
        PhpValue::Int(_) | PhpValue::Float(_) => true,
        PhpValue::Str(bytes) => numeric_bytes(bytes),
        _ => false,
    }
}

fn numeric_bytes(bytes: &[u8]) -> bool {
    let space = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = bytes.iter().position(|b| !space(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !space(b))
        .map_or(start, |e| e + 1);
    let mut t = &bytes[start..end.max(start)];
    if let Some((b'+' | b'-', rest)) = t.split_first() {
        t = rest;
    }
    let digits = |t: &[u8]| t.iter().take_while(|b| b.is_ascii_digit()).count();
    let whole = digits(t);
    t = &t[whole..];
    let mut fraction = 0;
    if let Some((b'.', rest)) = t.split_first() {
        fraction = digits(rest);
        t = &rest[fraction..];
    }
    if whole + fraction == 0 {
        return false;
    }
    if let Some((b'e' | b'E', rest)) = t.split_first() {
        let mut rest = rest;
        if let Some((b'+' | b'-', r)) = rest.split_first() {
            rest = r;
        }
        let exp = digits(rest);
        if exp == 0 {
            return false;
        }
        t = &rest[exp..];
    }
    t.is_empty()
}

/// `get_post()` through the use cases, for the hierarchy rules ([`post_ancestors`], [`crate::page_uri`]), which read
/// a post exactly where WordPress calls `get_post( $id )` with a non-zero id.
pub(crate) struct Reader<'a>(pub &'a PostsApi);

impl PostReader for Reader<'_> {
    fn post(&self, id: PostId) -> Result<Option<Post>, PostError> {
        Ok(self.0.instance(int(id.0))?.map(|l| l.post))
    }
}

impl PostsApi {
    /// `WP_Post::get_instance( $post_id )`: `None` (false) for an id below 1; otherwise the `posts` entry when it is
    /// usable ([`PostEntry::usable`]), put through `sanitize_post( …, 'raw' )` unless its `filter` is `raw`;
    /// otherwise `SELECT * … LIMIT 1` through [`PostRepository::find`](speedyspec_wp_posts_contracts::PostRepository::find),
    /// whose raw entry replaces the cached value with `wp_cache_set()` (not `add`: an unusable value may be there).
    pub(crate) fn instance(&self, id: i64) -> Result<Option<Loaded>, PostError> {
        Ok(match self.instance_entry(id)? {
            None => None,
            Some(found) => Some(match found {
                Instance::Shared(entry) => Loaded::from_properties(match pv(&entry)? {
                    PhpValue::Object { properties, .. } => properties,
                    // A plain raw entry is an object (PostEntry::is_plain_raw).
                    _ => Vec::new(),
                }),
                Instance::Cached(properties) => Loaded::from_properties(properties),
                Instance::Read(post) => Loaded {
                    properties: PostEntry::raw_properties(&post),
                    post: *post,
                },
            }),
        })
    }

    /// [`PostsApi::instance`] without building what its caller may not need: a plain raw entry
    /// ([`PostEntry::is_plain_raw`]) is the entry as the cache holds it; another usable entry is the `WP_Post`'s
    /// properties, moved out of the one copy the cache read made; a miss is the entity read (and cached).
    fn instance_entry(&self, id: i64) -> Result<Option<Instance>, PostError> {
        if id <= 0 {
            return Ok(None);
        }
        let key = HookValue::Int(id);
        // A plain raw entry is lent (its handle cloned); any other value is copied for the rules to read.
        let cached = self.cache_read(&key, "posts", |value| match value {
            Some(entry) if self.plain.check(entry) => Ok(Err(entry.clone())),
            value => Ok(Ok(value.map(pv).transpose()?)),
        })?;
        let cached = match cached {
            Err(shared) => return Ok(Some(Instance::Shared(shared))),
            Ok(copied) => copied,
        };
        if let Some(cached) = cached
            && PostEntry::usable(&cached).is_some()
            && let PhpValue::Object { mut properties, .. } = cached
        {
            let filter = get(&properties, "filter");
            if !filter.is_some_and(|f| is_str(f, "raw")) {
                sanitize_post_properties(&self.sanitize_ports(), &mut properties, "raw")?;
            }
            return Ok(Some(Instance::Cached(PostEntry::wp_post_properties_owned(
                properties,
            ))));
        }
        let Some(post) = self.d.repository.find(PostId(id as u64))? else {
            return Ok(None);
        };
        let entry = PostEntry::to_entry(&post);
        self.cache_set(&HookValue::Int(int(post.id.0)), &entry, "posts")?;
        Ok(Some(Instance::Read(Box::new(post))))
    }

    /// `get_post( $post )` with the `raw` filter: an id, or the global `$post` for [`PostRef::Current`] and for id 0
    /// (`empty( $post )`).
    pub(crate) fn resolve(&self, post: PostRef) -> Result<Option<Loaded>, PostError> {
        match post {
            PostRef::Id(PostId(0)) | PostRef::Current => match self.d.current.current() {
                Some(global) if !matches!(global, PhpValue::Null) => self.resolve_value(global),
                _ => Ok(None),
            },
            PostRef::Id(id) => self.instance(int(id.0)),
        }
    }

    /// `get_post( $post )` with the `raw` filter on a PHP value, branch by branch:
    /// - a `WP_Post` is used as it is when its `filter` is `raw`, else re-read by its `ID` (`WP_Post::filter( 'raw' )`);
    /// - another object with an empty `filter` is sanitized `raw` and becomes a `WP_Post`; one whose `filter` is
    ///   `raw` becomes a `WP_Post` as it is; one with an `ID` is re-read by it; any other gives `None`;
    /// - a numeric value is read by `(int)` it;
    /// - anything else gives `None`.
    pub(crate) fn resolve_value(&self, post: PhpValue) -> Result<Option<Loaded>, PostError> {
        match post {
            PhpValue::Object { class, properties } => {
                let filter = get(&properties, "filter");
                let raw = filter.is_some_and(|f| is_str(f, "raw"));
                if class.eq_ignore_ascii_case("WP_Post") {
                    if raw {
                        return Ok(Some(Loaded::from_properties(properties)));
                    }
                    let id = get(&properties, "ID").map_or(0, to_php_int);
                    return self.instance(id);
                }
                if filter.is_none_or(|f| !truthy(f)) {
                    let mut properties = properties;
                    sanitize_post_properties(&self.sanitize_ports(), &mut properties, "raw")?;
                    return Ok(Some(Loaded::from_properties(
                        PostEntry::wp_post_properties(&properties),
                    )));
                }
                if raw {
                    return Ok(Some(Loaded::from_properties(
                        PostEntry::wp_post_properties(&properties),
                    )));
                }
                match isset(&properties, "ID") {
                    Some(id) => self.instance(to_php_int(id)),
                    None => Ok(None),
                }
            }
            value if is_numeric(&value) => self.instance(to_php_int(&value)),
            _ => Ok(None),
        }
    }

    /// `get_post( $post, OBJECT, 'raw' )`: the raw post, `None` where WordPress returns `null`.
    pub fn get_post(&self, post: PostRef) -> Result<Option<Post>, PostError> {
        Ok(self.resolve(post)?.map(|l| l.post))
    }

    /// `get_post( $post, OBJECT, 'raw' )` as PHP holds it: the `WP_Post` object's properties.
    pub fn get_post_object(&self, post: PostRef) -> Result<Option<PhpValue>, PostError> {
        self.post_object(post)?
            .map(PostObject::into_value)
            .transpose()
    }

    /// `get_post( $post, OBJECT, 'raw' )` as the PHP edge builds it: a plain raw `posts` entry is lent as it is
    /// ([`PostObject::Entry`]), anything else is the `WP_Post` object.
    pub fn post_object(&self, post: PostRef) -> Result<Option<PostObject>, PostError> {
        if let PostRef::Id(id) = post
            && id.0 != 0
        {
            // As `resolve` reads an id, without the entity `get_post()` does not return.
            return Ok(self.instance_entry(int(id.0))?.map(|found| match found {
                Instance::Shared(entry) => PostObject::Entry(entry),
                Instance::Cached(properties) => PostObject::Object(PostEntry::wp_post(properties)),
                Instance::Read(post) => {
                    PostObject::Object(PostEntry::wp_post(PostEntry::raw_properties(&post)))
                }
            }));
        }
        Ok(self
            .resolve(post)?
            .map(|l| PostObject::Object(l.into_object())))
    }

    /// `get_post_ancestors( $post )` (post.php 1198-1223).
    pub fn get_post_ancestors(&self, post: PostRef) -> Result<Vec<PostId>, PostError> {
        match self.resolve(post)? {
            Some(loaded) => post_ancestors(&Reader(self), &loaded.post),
            None => Ok(Vec::new()),
        }
    }

    /// `get_post_field( $field, $post, $context )` (post.php 1252-1264), with `WP_Post::__isset()` and `__get()`
    /// (class-wp-post.php 327-404) for a field that is not a property: `ancestors`, `page_template`,
    /// `post_category`, `tags_input`, then any post meta key (`metadata_exists()`, then `get_post_meta( …, true )`
    /// sanitized for the object's `raw` filter). `''` when there is no post or no such field.
    pub fn get_post_field(
        &self,
        field: &[u8],
        post: PostRef,
        context: &str,
    ) -> Result<PhpValue, PostError> {
        let Some(loaded) = self.resolve(post)? else {
            return Ok(s(""));
        };
        let id = loaded.id();
        let key = PhpKey::Str(field.to_vec());
        let value = match loaded.properties.iter().find(|(k, _)| *k == key) {
            Some((_, PhpValue::Null)) => return Ok(s("")),
            Some((_, v)) => v.clone(),
            // Only an inaccessible property reaches __isset() and __get().
            None => match self.magic(&loaded, field)? {
                Some(v) => v,
                None => return Ok(s("")),
            },
        };
        sanitize_post_field_word(&self.sanitize_ports(), field, value, id, context)
    }

    /// `WP_Post::__isset( $key )` (class-wp-post.php 258-276) for the object with `properties`: the four magic keys
    /// always, another key when the post has meta of it.
    pub fn wp_post_isset(
        &self,
        properties: Vec<(PhpKey, PhpValue)>,
        key: &[u8],
    ) -> Result<bool, PostError> {
        if is_magic(key) {
            return Ok(true);
        }
        let loaded = Loaded::from_properties(properties);
        self.d
            .metadata
            .exists(
                &Self::post_meta(),
                Self::meta_object(&loaded),
                &MetaKey::new(key.to_vec()),
            )
            .map_err(meta_error)
    }

    /// `WP_Post::__get( $key )` (class-wp-post.php 286-329) for the object with `properties`: a magic key's value,
    /// else the post's meta of `key` (`get_post_meta( $this->ID, $key, true )`), sanitized for the object's `filter`.
    pub fn wp_post_get(
        &self,
        properties: Vec<(PhpKey, PhpValue)>,
        key: &[u8],
    ) -> Result<PhpValue, PostError> {
        let loaded = Loaded::from_properties(properties);
        if is_magic(key) {
            return Ok(self.magic(&loaded, key)?.unwrap_or(PhpValue::Null));
        }
        let value = self
            .d
            .metadata
            .get(
                &Self::post_meta(),
                Self::meta_object(&loaded),
                Some(&MetaKey::new(key.to_vec())),
                true,
            )
            .map_err(meta_error)?;
        self.filter_field(&loaded, key, value)
    }

    /// `WP_Post::to_array()` (class-wp-post.php 357-367): the object's properties, then each magic key `__get()`
    /// answers, set where the object holds it already and appended otherwise.
    pub fn wp_post_to_array(
        &self,
        properties: Vec<(PhpKey, PhpValue)>,
    ) -> Result<Vec<(PhpKey, PhpValue)>, PostError> {
        let loaded = Loaded::from_properties(properties);
        let mut array = loaded.properties.clone();
        for key in [
            &b"ancestors"[..],
            b"page_template",
            b"post_category",
            b"tags_input",
        ] {
            let value = self.magic(&loaded, key)?.unwrap_or(PhpValue::Null);
            let name = PhpKey::Str(key.to_vec());
            match array.iter_mut().find(|(k, _)| *k == name) {
                Some((_, slot)) => *slot = value,
                None => array.push((name, value)),
            }
        }
        Ok(array)
    }

    /// The meta object of a loaded post: its `ID`.
    fn meta_object(loaded: &Loaded) -> ObjectId {
        ObjectId(u64::try_from(loaded.id()).unwrap_or(0))
    }

    /// `sanitize_post_field( $key, $value, $this->ID, $this->filter )` when the object's `filter` is set, as `__get()`
    /// runs it.
    fn filter_field(
        &self,
        loaded: &Loaded,
        key: &[u8],
        value: PhpValue,
    ) -> Result<PhpValue, PostError> {
        match get(&loaded.properties, "filter") {
            Some(f) if truthy(f) => sanitize_post_field_word(
                &self.sanitize_ports(),
                key,
                value,
                loaded.id(),
                &String::from_utf8_lossy(&speedyspec_php_serialize::semantics::to_php_string(f)),
            ),
            _ => Ok(value),
        }
    }

    /// `WP_Post::__isset( $key )` then `__get( $key )` for a key that is not a set property; `None` when `__isset()`
    /// is false.
    fn magic(&self, loaded: &Loaded, key: &[u8]) -> Result<Option<PhpValue>, PostError> {
        let object = Self::meta_object(loaded);
        let meta = Self::post_meta();
        let filtered = |value: PhpValue| self.filter_field(loaded, key, value);
        if is_magic(key) {
            return Ok(Some(match key {
                b"page_template" => self
                    .d
                    .metadata
                    .get(
                        &meta,
                        object,
                        Some(&MetaKey::from("_wp_page_template")),
                        true,
                    )
                    .map_err(meta_error)?,
                b"post_category" => {
                    self.d
                        .terms
                        .post_term_fields(&loaded.object(), "category", "term_id")?
                }
                b"tags_input" => {
                    self.d
                        .terms
                        .post_term_fields(&loaded.object(), "post_tag", "name")?
                }
                _ => {
                    let ancestors = post_ancestors(&Reader(self), &loaded.post)?;
                    filtered(PhpValue::Array(
                        ancestors
                            .iter()
                            .enumerate()
                            .map(|(i, a)| (PhpKey::Int(i as i64), PhpValue::Int(int(a.0))))
                            .collect(),
                    ))?
                }
            }));
        }
        let key_value = MetaKey::new(key.to_vec());
        if !self
            .d
            .metadata
            .exists(&meta, object, &key_value)
            .map_err(meta_error)?
        {
            return Ok(None);
        }
        let value = self
            .d
            .metadata
            .get(&meta, object, Some(&key_value), true)
            .map_err(meta_error)?;
        Ok(Some(filtered(value)?))
    }

    /// `get_post_mime_type( $post )` (post.php 1277-1285): `None` where WordPress returns false.
    pub fn get_post_mime_type(&self, post: PostRef) -> Result<Option<MimeType>, PostError> {
        Ok(self.resolve(post)?.map(|l| l.post.mime_type))
    }

    /// `get_post_status( $post )` (post.php 1298-1355), as WordPress returns it: `false` with no post, otherwise the
    /// `get_post_status` filter's answer, which a callback may make any value.
    ///
    /// A `WP_Post` given explicitly whose `filter` is `sample` (`get_sample_permalink()`'s) is used as it is, not
    /// read again. The binding hands an object argument over as [`PostRef::Current`], so the current post is read
    /// that way. With no argument, WordPress reads a `sample`-filtered global again by its `ID` (on the edit screen
    /// `get_sample_permalink()` sets the filter on the global itself): the binding asks for [`PostRef::Id`] of the
    /// global's `ID` there, and a Rust caller does the same.
    pub fn get_post_status(&self, post: PostRef) -> Result<PhpValue, PostError> {
        let loaded = match post {
            PostRef::Id(PostId(0)) | PostRef::Current => match self.d.current.current() {
                Some(PhpValue::Object { class, properties })
                    if class.eq_ignore_ascii_case("WP_Post")
                        && isset(&properties, "filter").is_some_and(|f| is_str(f, "sample")) =>
                {
                    Some(Loaded::from_properties(properties))
                }
                Some(global) if !matches!(global, PhpValue::Null) => self.resolve_value(global)?,
                _ => None,
            },
            PostRef::Id(id) => self.instance(int(id.0))?,
        };
        match loaded {
            Some(loaded) => self.status_of(&loaded),
            None => Ok(PhpValue::Bool(false)),
        }
    }

    /// `get_post_status()` for a post already read. An inherited attachment status follows its parent's, and
    /// `get_post_status( $post->post_parent )` runs twice there, as in WordPress, each with its filter.
    fn status_of(&self, loaded: &Loaded) -> Result<PhpValue, PostError> {
        let post = &loaded.post;
        let attachment = post.post_type.as_str() == "attachment";
        let own = post.status.as_str();
        let parent = crate::hierarchy::parent_id(post);
        let status = if attachment && own == "inherit" {
            if parent.0 == 0 || self.instance(int(parent.0))?.is_none() || post.id == parent {
                s("publish")
            } else if is_str(&self.get_post_status(PostRef::Id(parent))?, "trash") {
                let meta = self
                    .d
                    .metadata
                    .get(
                        &Self::post_meta(),
                        ObjectId(parent.0),
                        Some(&MetaKey::from("_wp_trash_meta_status")),
                        true,
                    )
                    .map_err(meta_error)?;
                if truthy(&meta) { meta } else { s("publish") }
            } else {
                self.get_post_status(PostRef::Id(parent))?
            }
        } else if attachment && !matches!(own, "private" | "trash" | "auto-draft") {
            s("publish")
        } else {
            s(own)
        };
        self.filter("get_post_status", status, || vec![hv(&loaded.object())])
    }

    /// `get_post_type( $post )` (post.php 1622-1629): `None` where WordPress returns false.
    pub fn get_post_type(&self, post: PostRef) -> Result<Option<PostTypeName>, PostError> {
        Ok(self.resolve(post)?.map(|l| l.post.post_type))
    }

    /// `wp_get_post_parent_id( $post )` (post.php 8503-8511): `None` (false) when there is no post, otherwise the
    /// parent, `PostId(0)` for none (WordPress returns the int 0 there, not false).
    pub fn wp_get_post_parent_id(&self, post: PostRef) -> Result<Option<PostId>, PostError> {
        Ok(self
            .resolve(post)?
            .map(|l| crate::hierarchy::parent_id(&l.post)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_strings_follow_php_8() {
        for yes in ["2", " 2", "2 ", "1.9", ".5", "-3", "+3", "1e3", " 1E-2\n"] {
            assert!(numeric_bytes(yes.as_bytes()), "{yes}");
        }
        for no in ["", " ", "abc", "1abc", ".", "1e", "--1", "0x1A", "1 2"] {
            assert!(!numeric_bytes(no.as_bytes()), "{no}");
        }
    }
}

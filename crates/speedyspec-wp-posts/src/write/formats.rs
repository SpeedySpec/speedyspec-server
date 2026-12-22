//! post-formats.php on [`PostWritesApi`] (WordPress 7.2-RC2): the post format readers and writer, the format
//! strings and links, and the four callbacks WordPress hooks in default-filters.php (`request`, `term_link`,
//! `get_post_format`, `get_terms`, `wp_get_object_terms`). The terms go through the taxonomy port, the URLs through
//! the site URLs and rewrite ports.
//!
//! The three term callbacks share one Strategy, [`PostWritesApi::post_format_term_name`]: a format term's name is its
//! format's string. They answer what to rename ([`TermRenames`]); the PHP edge sets the names on the live term
//! objects, which callers hold by handle.

use speedyspec_php_serialize::semantics::{get, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{PostArg, PostError, PostWriteError};

use crate::hook::hv;
use crate::key::sanitize_key;
use crate::read::truthy;
use crate::write::api::PostWritesApi;
use crate::write::comments::array_key;
use crate::write::php::{Items, key, s};

/// The prefix of a format term's slug.
const PREFIX: &[u8] = b"post-format-";

/// The formats, in `get_post_format_strings()`'s order.
const FORMATS: [(&str, &str); 10] = [
    ("standard", "Standard"),
    ("aside", "Aside"),
    ("chat", "Chat"),
    ("gallery", "Gallery"),
    ("link", "Link"),
    ("image", "Image"),
    ("quote", "Quote"),
    ("status", "Status"),
    ("video", "Video"),
    ("audio", "Audio"),
];

/// What a terms callback renames.
#[derive(Clone, Debug, PartialEq)]
pub enum TermRenames {
    /// Nothing: the terms go back as they came.
    Unchanged,
    /// `fields => names`: the new list of names.
    Names(PhpValue),
    /// Each term object at its key gets the name.
    Objects(Vec<(PhpKey, PhpValue)>),
}

/// `str_replace( 'post-format-', '', $text )`.
fn short(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        if rest.starts_with(PREFIX) {
            rest = &rest[PREFIX.len()..];
        } else {
            out.push(rest[0]);
            rest = &rest[1..];
        }
    }
    out
}

/// `str_replace( $search, $replace, $subject )`.
fn replace(subject: &[u8], search: &[u8], with: &[u8]) -> Vec<u8> {
    if search.is_empty() {
        return subject.to_vec();
    }
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(search) {
            out.extend_from_slice(with);
            i += search.len();
        } else {
            out.push(subject[i]);
            i += 1;
        }
    }
    out
}

/// A term object's property, when the value is an object that has it.
fn property<'a>(term: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match term {
        PhpValue::Object { properties, .. } => {
            get(properties, name).filter(|v| **v != PhpValue::Null)
        }
        _ => None,
    }
}

/// `(array) $value` as a list of values.
fn as_list(value: &PhpValue) -> Vec<PhpValue> {
    match value {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        PhpValue::Object { properties, .. } => properties.iter().map(|(_, v)| v.clone()).collect(),
        PhpValue::Null => Vec::new(),
        other => vec![other.clone()],
    }
}

impl PostWritesApi {
    /// `get_post_format_strings()`: each format's slug and its `_x( …, 'Post format' )` label.
    pub fn post_format_strings(&self) -> Result<Vec<(&'static str, String)>, PostError> {
        FORMATS
            .iter()
            .map(|(slug, label)| {
                Ok((
                    *slug,
                    self.d.translator.translate(label, Some("Post format"))?,
                ))
            })
            .collect()
    }

    /// `get_post_format_slugs()`: `slug => slug`, from `array_keys( get_post_format_strings() )`, so the ten labels are
    /// translated (and `gettext_with_context` fires) on each call, as WordPress does.
    pub fn post_format_slugs(&self) -> Result<PhpValue, PostError> {
        Ok(PhpValue::Array(
            self.post_format_strings()?
                .into_iter()
                .map(|(slug, _)| (key(slug), s(slug)))
                .collect(),
        ))
    }

    /// Whether `slug` is a key of `get_post_format_slugs()`, which is called (and translates) as WordPress calls it.
    fn is_post_format_slug(&self, slug: &[u8]) -> Result<bool, PostError> {
        Ok(self
            .post_format_strings()?
            .iter()
            .any(|(f, _)| f.as_bytes() == slug))
    }

    /// `get_post_format_string( $slug )`: the standard label for a falsy slug, `''` for one that is not a format.
    pub fn post_format_string(&self, slug: &PhpValue) -> Result<PhpValue, PostError> {
        let wanted: Vec<u8> = if truthy(slug) {
            to_php_string(slug)
        } else {
            b"standard".to_vec()
        };
        Ok(self
            .post_format_strings()?
            .into_iter()
            .find(|(slug, _)| slug.as_bytes() == wanted.as_slice())
            .map_or_else(|| s(""), |(_, label)| s(&label)))
    }

    /// The term-name Strategy: a format term's name from its slug,
    /// `get_post_format_string( str_replace( 'post-format-', '', $slug ) )`.
    pub fn post_format_term_name(&self, slug: &PhpValue) -> Result<PhpValue, PostError> {
        self.post_format_string(&PhpValue::Str(short(&to_php_string(slug))))
    }

    /// `sanitize_key( $key )`: a scalar lowercased and kept to `[a-z0-9_-]` (anything else is `''`), then the
    /// `sanitize_key` filter with the key as given.
    fn sanitize_key_value(&self, raw: &PhpValue) -> Result<Vec<u8>, PostError> {
        let clean = match raw {
            PhpValue::Null | PhpValue::Array(_) | PhpValue::Object { .. } => String::new(),
            scalar => sanitize_key(&to_php_string(scalar)),
        };
        let filtered = self.filter("sanitize_key", s(&clean), || vec![hv(raw)])?;
        Ok(to_php_string(&filtered))
    }

    /// `get_post_format( $post )`: `false` for no post, a type without `post-formats` support or no format term;
    /// else the first format term's slug without its prefix. The theme's support does not count.
    pub fn get_post_format(&self, post: PostArg) -> Result<PhpValue, PostError> {
        let Some(object) = self.post_arg(post)? else {
            return Ok(PhpValue::Bool(false));
        };
        if !self
            .d
            .supports
            .supports(object.post.post_type.as_str(), "post-formats")
        {
            return Ok(PhpValue::Bool(false));
        }
        let terms = self
            .d
            .taxonomy
            .get_the_terms(object.post.id, "post_format")?;
        let first = match &terms {
            PhpValue::Array(items) if !items.is_empty() => items[0].1.clone(),
            _ => return Ok(PhpValue::Bool(false)),
        };
        let slug = property(&first, "slug")
            .map(to_php_string)
            .unwrap_or_default();
        Ok(PhpValue::Str(short(&slug)))
    }

    /// `has_post_format( $format, $post )`: `has_term()` with each format `sanitize_key()`ed and prefixed; an empty
    /// `$format` asks for any format.
    pub fn has_post_format(&self, format: &PhpValue, post: &PhpValue) -> Result<bool, PostError> {
        let mut prefixed: Items = Vec::new();
        if truthy(format) {
            for single in as_list(format) {
                let slug = [PREFIX, &self.sanitize_key_value(&single)?].concat();
                let at = i64::try_from(prefixed.len()).unwrap_or(i64::MAX);
                prefixed.push((PhpKey::Int(at), PhpValue::Str(slug)));
            }
        }
        self.d
            .taxonomy
            .has_term(&PhpValue::Array(prefixed), "post_format", post)
    }

    /// `set_post_format( $post, $format )`: `invalid_post` for no post; a non-empty format is `sanitize_key()`ed and
    /// prefixed, `standard` or an unknown one becoming `''`; then `wp_set_post_terms( $post->ID, $format,
    /// 'post_format' )`'s answer.
    pub fn set_post_format(
        &self,
        post: PostArg,
        format: &PhpValue,
    ) -> Result<Result<PhpValue, PostWriteError>, PostError> {
        let Some(object) = self.post_arg(post)? else {
            return Ok(Err(PostWriteError::InvalidPost));
        };
        let mut terms = format.clone();
        if truthy(format) {
            let slug = self.sanitize_key_value(format)?;
            // `'standard' === $format || ! in_array( $format, get_post_format_slugs(), true )`: the slugs are only read
            // when the format is not `standard`.
            terms = if slug.as_slice() == b"standard" || !self.is_post_format_slug(&slug)? {
                s("")
            } else {
                PhpValue::Str([PREFIX, &slug].concat())
            };
        }
        let id = i64::try_from(object.post.id.0).unwrap_or(i64::MAX);
        Ok(Ok(self.wp_set_post_terms(
            id,
            terms,
            "post_format",
            false,
        )?))
    }

    /// `get_post_format_link( $format )`: the format term's link, `false` when there is no such term (or a
    /// `WP_Error`).
    pub fn get_post_format_link(&self, format: &PhpValue) -> Result<PhpValue, PostError> {
        let slug = [PREFIX, &to_php_string(format)].concat();
        let term = self.d.taxonomy.term_by("slug", &slug, "post_format")?;
        if !truthy(&term)
            || matches!(&term, PhpValue::Object { class, .. } if class.eq_ignore_ascii_case("WP_Error"))
        {
            return Ok(PhpValue::Bool(false));
        }
        self.d.taxonomy.term_link(&term)
    }

    /// `_post_format_request( $qvs )`: a `post_format` that is a format's slug gets its prefix, and outside the admin
    /// `post_type` becomes the format taxonomy's object types.
    pub fn post_format_request(&self, qvs: PhpValue) -> Result<PhpValue, PostError> {
        let PhpValue::Array(mut items) = qvs else {
            return Ok(qvs);
        };
        let Some(at) = items
            .iter()
            .position(|(k, v)| *k == key("post_format") && *v != PhpValue::Null)
        else {
            return Ok(PhpValue::Array(items));
        };
        // `$slugs = get_post_format_slugs()`, read once `post_format` is set, whatever its value.
        let slugs = self.post_format_strings()?;
        let wanted = match &items[at].1 {
            PhpValue::Array(_) | PhpValue::Object { .. } => None,
            value => Some(array_key(&to_php_string(value))),
        };
        if let Some(PhpKey::Str(slug)) = wanted
            && slugs.iter().any(|(f, _)| f.as_bytes() == slug.as_slice())
        {
            items[at].1 = PhpValue::Str([PREFIX, &slug].concat());
        }
        let object_type = self.d.taxonomy.taxonomy_object_type("post_format")?;
        if !self.d.posts.d.site.is_admin()? {
            let value = object_type.unwrap_or(PhpValue::Null);
            match items.iter_mut().find(|(k, _)| *k == key("post_type")) {
                Some((_, held)) => *held = value,
                None => items.push((key("post_type"), value)),
            }
        }
        Ok(PhpValue::Array(items))
    }

    /// `_post_format_link( $link, $term, $taxonomy )`: a format term's link shows the short slug, in the path with an
    /// extra permastruct, else as the `post_format` query argument. Another taxonomy's link stays.
    pub fn post_format_link(
        &self,
        link: &PhpValue,
        term: &PhpValue,
        taxonomy: &PhpValue,
    ) -> Result<PhpValue, PostError> {
        if *taxonomy != s("post_format") {
            return Ok(link.clone());
        }
        let slug = property(term, "slug")
            .map(to_php_string)
            .unwrap_or_default();
        let link = to_php_string(link);
        if self.d.rewrite.extra_permastruct("post_format")? {
            let from = [b"/".as_slice(), &slug].concat();
            let to = [b"/".as_slice(), &short(&slug)].concat();
            return Ok(PhpValue::Str(replace(&link, &from, &to)));
        }
        let link = self.d.posts.d.site.remove_query_arg("post_format", &link)?;
        Ok(PhpValue::Str(self.d.posts.d.site.add_query_arg(
            "post_format",
            &short(&slug),
            &link,
        )?))
    }

    /// `_post_format_get_term( $term )`: the name a term with a slug gets, `None` for one without.
    pub fn post_format_get_term(&self, term: &PhpValue) -> Result<Option<PhpValue>, PostError> {
        property(term, "slug")
            .map(|slug| self.post_format_term_name(slug))
            .transpose()
    }

    /// `_post_format_get_terms( $terms, $taxonomies, $args )`: when `post_format` is among the taxonomies, every name
    /// of a `fields => names` list becomes its format's string, else every format term object is renamed.
    pub fn post_format_get_terms(
        &self,
        terms: &PhpValue,
        taxonomies: &PhpValue,
        args: &PhpValue,
    ) -> Result<TermRenames, PostError> {
        if !as_list(taxonomies).contains(&s("post_format")) {
            return Ok(TermRenames::Unchanged);
        }
        let names = match args {
            PhpValue::Array(items) => items
                .iter()
                .any(|(k, v)| *k == key("fields") && *v == s("names")),
            _ => false,
        };
        if names {
            let PhpValue::Array(items) = terms else {
                return Ok(TermRenames::Unchanged);
            };
            let renamed = items
                .iter()
                .map(|(order, name)| Ok((order.clone(), self.post_format_term_name(name)?)))
                .collect::<Result<_, PostError>>()?;
            return Ok(TermRenames::Names(PhpValue::Array(renamed)));
        }
        Ok(TermRenames::Objects(
            self.post_format_wp_get_object_terms(terms)?,
        ))
    }

    /// `_post_format_wp_get_object_terms( $terms )`: each term object of `post_format` and the name it gets.
    pub fn post_format_wp_get_object_terms(
        &self,
        terms: &PhpValue,
    ) -> Result<Vec<(PhpKey, PhpValue)>, PostError> {
        let PhpValue::Array(items) = terms else {
            return Ok(Vec::new());
        };
        let mut renamed = Vec::new();
        for (order, term) in items {
            if property(term, "taxonomy") == Some(&s("post_format")) {
                let slug = property(term, "slug").cloned().unwrap_or(PhpValue::Null);
                renamed.push((order.clone(), self.post_format_term_name(&slug)?));
            }
        }
        Ok(renamed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_drops_every_prefix() {
        assert_eq!(short(b"post-format-aside"), b"aside");
        assert_eq!(short(b"xpost-format-post-format-y"), b"xy");
    }
}

//! The post term wrappers on [`PostWritesApi`] (post.php, 7.2-RC2): `wp_get_post_categories()`,
//! `wp_get_post_tags()`, `wp_get_post_terms()`, `wp_set_post_terms()` and its callers, `wp_set_post_categories()`,
//! `_update_term_count_on_transition_post_status()` and `wp_queue_posts_for_term_meta_lazyload()`. Each shapes its
//! arguments as WordPress does and hands the term work to the taxonomy port (`wp_get_object_terms()`,
//! `wp_set_object_terms()`, `wp_update_term_count()`, `wp_lazyload_term_meta()`).

use speedyspec_php_serialize::semantics::{is_empty, to_array, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{PostError, PostRef, PostTypeName};

use crate::read::is_numeric;
use crate::write::api::{PostWritesApi, post_id};
use crate::write::insert::id_and_type;
use crate::write::php::{Items, identical, is_str, key, s, wp_parse_args};

/// The characters `trim( $terms, " \n\t\r\0\x0B," )` removes.
fn trimmed(text: &[u8]) -> &[u8] {
    let strip = |b: &u8| matches!(b, b' ' | b'\n' | b'\t' | b'\r' | 0 | 0x0b | b',');
    let start = text.iter().position(|b| !strip(b)).unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|b| !strip(b))
        .map_or(start, |e| e + 1);
    &text[start..end.max(start)]
}

/// `str_replace( $search, $replace, $subject )` for one search string.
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

/// `array_unique()`: the first of each equal value (compared as strings, as PHP's default flag does), keys kept.
fn array_unique(items: Items) -> Items {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    items
        .into_iter()
        .filter(|(_, v)| {
            let text = to_php_string(v);
            if seen.contains(&text) {
                false
            } else {
                seen.push(text);
                true
            }
        })
        .collect()
}

impl PostWritesApi {
    /// `wp_get_post_categories( $post_id, $args )`: `wp_get_object_terms()` on `category`, `fields` `ids` unless
    /// `$args` says otherwise.
    pub fn wp_get_post_categories(&self, post: i64, args: PhpValue) -> Result<PhpValue, PostError> {
        self.post_terms(post, &s("category"), args, "ids")
    }

    /// `wp_get_post_tags( $post_id, $args )`: [`PostWritesApi::wp_get_post_terms`] on `post_tag`.
    pub fn wp_get_post_tags(&self, post: i64, args: PhpValue) -> Result<PhpValue, PostError> {
        self.wp_get_post_terms(post, &s("post_tag"), args)
    }

    /// `wp_get_post_terms( $post_id, $taxonomy, $args )`: `wp_get_object_terms()`, `fields` `all` unless `$args` says
    /// otherwise. `taxonomy` is a name or a list of names.
    pub fn wp_get_post_terms(
        &self,
        post: i64,
        taxonomy: &PhpValue,
        args: PhpValue,
    ) -> Result<PhpValue, PostError> {
        self.post_terms(post, taxonomy, args, "all")
    }

    fn post_terms(
        &self,
        post: i64,
        taxonomy: &PhpValue,
        args: PhpValue,
        fields: &str,
    ) -> Result<PhpValue, PostError> {
        let args = wp_parse_args(args, vec![(key("fields"), s(fields))], |parsed| {
            self.filter("wp_parse_str", parsed, Vec::new)
        })?;
        self.d
            .taxonomy
            .get_object_terms(post_id(post), taxonomy, &PhpValue::Array(args))
    }

    /// `wp_set_post_terms( $post_id, $terms, $taxonomy, $append )`: `false` for post 0; an empty `$terms` is none; a
    /// string is split on commas (the translated tag delimiter first becoming one) after trimming spaces and commas
    /// from its ends; a hierarchical taxonomy's terms are `intval()`ed and made unique; then `wp_set_object_terms()`.
    pub fn wp_set_post_terms(
        &self,
        post: i64,
        terms: PhpValue,
        taxonomy: &str,
        append: bool,
    ) -> Result<PhpValue, PostError> {
        if post == 0 {
            return Ok(PhpValue::Bool(false));
        }
        let mut list: Items = if is_empty(&terms) {
            Vec::new()
        } else if let PhpValue::Array(items) = terms {
            items
        } else {
            let comma = self.d.translator.translate(",", Some("tag delimiter"))?;
            let mut text = to_php_string(&terms);
            if "," != comma {
                text = replace(&text, comma.as_bytes(), b",");
            }
            trimmed(&text)
                .split(|b| *b == b',')
                .enumerate()
                .map(|(i, part)| (PhpKey::Int(i as i64), PhpValue::Str(part.to_vec())))
                .collect()
        };
        if self.d.taxonomy.is_taxonomy_hierarchical(taxonomy)? {
            list = array_unique(
                list.into_iter()
                    .map(|(k, v)| (k, PhpValue::Int(to_php_int(&v))))
                    .collect(),
            );
        }
        self.d
            .taxonomy
            .set_object_terms(post_id(post), &PhpValue::Array(list), taxonomy, append)
    }

    /// `wp_set_post_tags( $post_id, $tags, $append )`.
    pub fn wp_set_post_tags(
        &self,
        post: i64,
        tags: PhpValue,
        append: bool,
    ) -> Result<PhpValue, PostError> {
        self.wp_set_post_terms(post, tags, "post_tag", append)
    }

    /// `wp_add_post_tags( $post_id, $tags )`: the tags appended.
    pub fn wp_add_post_tags(&self, post: i64, tags: PhpValue) -> Result<PhpValue, PostError> {
        self.wp_set_post_tags(post, tags, true)
    }

    /// `wp_set_post_categories( $post_id, $post_categories, $append )`: `(array)` the categories; none gives the
    /// `default_category` option (not appended) to a type `default_category_post_types` lists (`post` always) that
    /// has categories and is not an auto-draft, and an empty list otherwise; a single `''` is `true` and nothing is
    /// set; then [`PostWritesApi::wp_set_post_terms`] on `category`.
    pub fn wp_set_post_categories(
        &self,
        post: i64,
        categories: PhpValue,
        append: bool,
    ) -> Result<PhpValue, PostError> {
        let id = post_id(post);
        let posts = &self.d.posts;
        let post_type = posts.get_post_type(PostRef::Id(id))?;
        let status = posts.get_post_status(PostRef::Id(id))?;
        let mut append = append;
        let categories = to_array(categories);
        let categories = if categories.is_empty() {
            let types = self.filter(
                "default_category_post_types",
                PhpValue::Array(Vec::new()),
                Vec::new,
            )?;
            let types = speedyspec_php_serialize::semantics::array_merge(
                to_array(types),
                vec![(PhpKey::Int(0), s("post"))],
            );
            let type_value = post_type
                .as_ref()
                .map_or(PhpValue::Bool(false), |t| s(t.as_str()));
            let listed = types.iter().any(|(_, t)| identical(t, &type_value));
            let in_category = match &post_type {
                Some(t) => self.d.taxonomy.is_object_in_taxonomy(t, "category")?,
                None => false,
            };
            if listed && in_category && !is_str(&status, "auto-draft") {
                append = false;
                vec![(PhpKey::Int(0), self.option("default_category")?)]
            } else {
                Vec::new()
            }
        } else if categories.len() == 1 && identical(&categories[0].1, &s("")) {
            return Ok(PhpValue::Bool(true));
        } else {
            categories
        };
        self.wp_set_post_terms(post, PhpValue::Array(categories), "category", append)
    }

    /// `_update_term_count_on_transition_post_status( $new_status, $old_status, $post )`: for a real change, each of
    /// the post type's taxonomies whose counted statuses (`update_post_term_count_statuses`, `publish` by default)
    /// hold exactly one of the two gets `wp_update_term_count()` on the post's term taxonomy ids.
    pub fn update_term_count_on_transition_post_status(
        &self,
        new: &str,
        old: &str,
        post: &HookValue,
    ) -> Result<(), PostError> {
        if new == old {
            return Ok(());
        }
        let properties = self.d.objects.read(post)?.unwrap_or_default();
        let (id, post_type) = id_and_type(&properties);
        for (name, object) in self
            .d
            .taxonomy
            .taxonomy_objects(&PostTypeName::new(&post_type))?
        {
            let counted = self.filter(
                "update_post_term_count_statuses",
                PhpValue::Array(vec![(PhpKey::Int(0), s("publish"))]),
                || vec![object.clone()],
            )?;
            let counted = to_array(counted);
            let holds = |status: &str| counted.iter().any(|(_, v)| identical(v, &s(status)));
            if holds(old) == holds(new) {
                continue;
            }
            let args = PhpValue::Array(vec![(key("fields"), s("tt_ids"))]);
            let tt_ids = self.d.taxonomy.get_object_terms(id, &s(&name), &args)?;
            self.d.taxonomy.update_term_count(&tt_ids, &name)?;
        }
        Ok(())
    }

    /// `wp_queue_posts_for_term_meta_lazyload( $posts )`: the term ids cached in `{$taxonomy}_relationships` for each
    /// `WP_Post`'s taxonomies (an id, or an object's `term_id`), unique, to `wp_lazyload_term_meta()`.
    pub fn wp_queue_posts_for_term_meta_lazyload(&self, posts: &PhpValue) -> Result<(), PostError> {
        let mut taxonomies_of: Vec<(Vec<u8>, Vec<String>)> = Vec::new();
        let mut prime: Vec<(String, Vec<HookValue>)> = Vec::new();
        if let PhpValue::Array(items) = posts {
            for (_, post) in items {
                let PhpValue::Object { class, properties } = post else {
                    continue;
                };
                if !class.eq_ignore_ascii_case("WP_Post") {
                    continue;
                }
                let get = |name: &str| properties.iter().find(|(k, _)| *k == key(name));
                let post_type = get("post_type")
                    .map(|(_, v)| to_php_string(v))
                    .unwrap_or_default();
                let id = get("ID").map(|(_, v)| v.clone()).unwrap_or(PhpValue::Null);
                let names = match taxonomies_of.iter().find(|(t, _)| *t == post_type) {
                    Some((_, names)) => names.clone(),
                    None => {
                        let names = self.d.taxonomy.object_taxonomies(&PostTypeName::new(
                            String::from_utf8_lossy(&post_type).as_ref(),
                        ))?;
                        taxonomies_of.push((post_type, names.clone()));
                        names
                    }
                };
                for name in names {
                    let id = speedyspec_php_serialize::to_hook_value(&id);
                    match prime.iter_mut().find(|(t, _)| *t == name) {
                        Some((_, ids)) => ids.push(id),
                        None => prime.push((name, vec![id])),
                    }
                }
            }
        }
        let mut term_ids: Vec<i64> = Vec::new();
        for (taxonomy, ids) in prime {
            let cached = self
                .d
                .posts
                .cache_get_multiple(&ids, &format!("{taxonomy}_relationships"))?;
            for (_, list) in cached {
                if is_empty(&list) {
                    continue;
                }
                let PhpValue::Array(list) = list else {
                    continue;
                };
                for (_, term) in list {
                    if is_numeric(&term) {
                        term_ids.push(to_php_int(&term));
                    } else if let PhpValue::Object { properties, .. } = &term
                        && let Some((_, id)) = properties.iter().find(|(k, _)| *k == key("term_id"))
                    {
                        term_ids.push(to_php_int(id));
                    }
                }
            }
        }
        let mut unique = Vec::new();
        for id in term_ids {
            if !unique.contains(&id) {
                unique.push(id);
            }
        }
        self.d.taxonomy.lazyload_term_meta(&unique)
    }
}

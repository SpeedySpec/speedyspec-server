//! post.php's comment, ping and admin menu functions on [`PostWritesApi`] (WordPress 7.2-RC2):
//! `wp_trash_post_comments()`, `wp_untrash_post_comments()`, `trackback_url_list()` and `_add_post_type_submenus()`.
//! The comment statuses go through [`PostCommentStatuses`](speedyspec_wp_posts_contracts::PostCommentStatuses)
//! (Repository), the kept statuses through the post meta, and the rest through the comments and admin menu ports.

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{PostArg, PostError};

use crate::hook::hv;
use crate::list::post_types;
use crate::read::truthy;
use crate::write::api::{PostWritesApi, int};
use crate::write::php::{Items, identical, key};

/// `$array[ $key ] = $value`: a held key keeps its place.
fn set_key(items: &mut Items, k: PhpKey, value: PhpValue) {
    match items.iter_mut().find(|(held, _)| *held == k) {
        Some((_, held)) => *held = value,
        None => items.push((k, value)),
    }
}

/// The trash meta key `wp_trash_post_comments()` keeps the statuses in.
const KEPT: &[u8] = b"_wp_trash_meta_comments_status";

/// An array key as PHP makes it from text: a canonical decimal integer becomes an int key.
pub(crate) fn array_key(text: &[u8]) -> PhpKey {
    let canonical = match text {
        [b'0'] => true,
        [b'-', rest @ ..] => {
            matches!(rest.first(), Some(b'1'..=b'9')) && rest.iter().all(u8::is_ascii_digit)
        }
        _ => matches!(text.first(), Some(b'1'..=b'9')) && text.iter().all(u8::is_ascii_digit),
    };
    match std::str::from_utf8(text)
        .ok()
        .filter(|_| canonical)
        .and_then(|t| t.parse().ok())
    {
        Some(n) => PhpKey::Int(n),
        None => PhpKey::Str(text.to_vec()),
    }
}

/// A key as an int, as `intval()` reads it.
fn key_int(k: &PhpKey) -> i64 {
    match k {
        PhpKey::Int(n) => *n,
        PhpKey::Str(t) => to_php_int(&PhpValue::Str(t.clone())),
    }
}

/// PHP's `trim()` with its default characters.
fn trim(text: &[u8]) -> &[u8] {
    let strip = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0 | 0x0b);
    let start = text.iter().position(|b| !strip(b)).unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|b| !strip(b))
        .map_or(start, |e| e + 1);
    &text[start..end.max(start)]
}

impl PostWritesApi {
    /// `wp_trash_post_comments( $post )`: no post is `null`; `trash_post_comments`; no comments is `null`; else each
    /// comment's status kept in `_wp_trash_meta_comments_status` (`id => status`), every comment `post-trashed`, the
    /// comment cache cleaned for those ids, `trashed_post_comments` with the kept statuses, and the answer
    /// `$wpdb->update()` gave (the rows changed, or `false`).
    pub fn wp_trash_post_comments(&self, post: PostArg) -> Result<PhpValue, PostError> {
        let Some(object) = self.post_arg(post)? else {
            return Ok(PhpValue::Null);
        };
        let id = object.post.id;
        self.action("trash_post_comments", || vec![HookValue::Int(int(id))])?;
        let rows = self.d.comment_statuses.statuses(id)?;
        if rows.is_empty() {
            return Ok(PhpValue::Null);
        }
        let mut statuses: Items = Vec::new();
        for (comment, status) in rows {
            set_key(&mut statuses, array_key(&comment), PhpValue::Str(status));
        }
        let statuses = PhpValue::Array(statuses);
        self.add_meta(id, KEPT, statuses.clone(), false)?;
        let result = self.d.comment_statuses.trash(id)?;
        let ids: Vec<i64> = match &statuses {
            PhpValue::Array(items) => items.iter().map(|(k, _)| key_int(k)).collect(),
            _ => Vec::new(),
        };
        self.d.comments.clean_comment_cache(&ids)?;
        self.action("trashed_post_comments", || {
            vec![HookValue::Int(int(id)), hv(&statuses)]
        })?;
        Ok(result.map_or(PhpValue::Bool(false), |rows| {
            PhpValue::Int(i64::try_from(rows).unwrap_or(i64::MAX))
        }))
    }

    /// `wp_untrash_post_comments( $post )`: no post is `null`; no kept statuses is `true`; else
    /// `untrash_post_comments`, each status restored to its comments (grouped by status in first-seen order, a kept
    /// `post-trashed` restored as `0`), the comment cache cleaned, the kept statuses deleted,
    /// `untrashed_post_comments`, and `null`.
    pub fn wp_untrash_post_comments(&self, post: PostArg) -> Result<PhpValue, PostError> {
        let Some(object) = self.post_arg(post)? else {
            return Ok(PhpValue::Null);
        };
        let id = object.post.id;
        let statuses = self.get_meta(id, KEPT, true)?;
        if !truthy(&statuses) {
            return Ok(PhpValue::Bool(true));
        }
        self.action("untrash_post_comments", || vec![HookValue::Int(int(id))])?;
        let items = match &statuses {
            PhpValue::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        let mut groups: Vec<(Vec<u8>, Vec<i64>)> = Vec::new();
        for (comment, status) in &items {
            let status = to_php_string(status);
            let comment = key_int(comment);
            match groups.iter_mut().find(|(s, _)| *s == status) {
                Some((_, ids)) => ids.push(comment),
                None => groups.push((status, vec![comment])),
            }
        }
        for (status, ids) in groups {
            let status = if status.as_slice() == b"post-trashed" {
                b"0".to_vec()
            } else {
                status
            };
            self.d.comment_statuses.restore(&status, &ids)?;
        }
        let ids: Vec<i64> = items.iter().map(|(k, _)| key_int(k)).collect();
        self.d.comments.clean_comment_cache(&ids)?;
        self.delete_meta(id, KEPT)?;
        self.action("untrashed_post_comments", || vec![HookValue::Int(int(id))])?;
        Ok(PhpValue::Null)
    }

    /// `trackback_url_list( $tb_list, $post_id )`: for a non-empty list and a post, the excerpt (the post's excerpt,
    /// else its content, tags stripped, cut to 252 bytes and `&hellip;` when longer than 255), then `trackback()` for
    /// each comma-separated URL, trimmed, with the unslashed title. `post` is `get_post( $post_id )`'s argument and
    /// `post_id` the id `trackback()` receives.
    pub fn trackback_url_list(
        &self,
        tb_list: &PhpValue,
        post: PostArg,
        post_id: i64,
    ) -> Result<(), PostError> {
        if is_empty(tb_list) {
            return Ok(());
        }
        let Some(object) = self.post_arg(post)? else {
            return Ok(());
        };
        let source = if truthy(&PhpValue::Str(object.post.excerpt.clone())) {
            &object.post.excerpt
        } else {
            &object.post.content
        };
        let mut excerpt = self.d.formatting.strip_tags(source)?;
        if excerpt.len() > 255 {
            excerpt.truncate(252);
            excerpt.extend_from_slice(b"&hellip;");
        }
        let title = to_php_string(&crate::write::php::wp_unslash(PhpValue::Str(
            object.post.title.clone(),
        )));
        for url in to_php_string(tb_list).split(|b| *b == b',') {
            self.d
                .comments
                .trackback(trim(url), &title, &excerpt, post_id)?;
        }
        Ok(())
    }

    /// `_add_post_type_submenus()`: for each type with `show_ui` whose `show_in_menu` is a string (neither empty nor
    /// `true`), `add_submenu_page( $show_in_menu, $labels->name, $labels->all_items, $cap->edit_posts,
    /// "edit.php?post_type=$ptype" )`, in registration order.
    pub fn add_post_type_submenus(&self) -> Result<(), PostError> {
        let shown = [(key("show_ui"), PhpValue::Bool(true))];
        for (name, post_type) in post_types(&*self.d.posts.d.types, &shown, "and") {
            let show_in_menu = post_type
                .get("show_in_menu")
                .cloned()
                .unwrap_or(PhpValue::Null);
            if !truthy(&show_in_menu) || identical(&show_in_menu, &PhpValue::Bool(true)) {
                continue;
            }
            let of = |object: &str, field: &str| -> PhpValue {
                match post_type.get(object) {
                    Some(PhpValue::Object { properties, .. }) => properties
                        .iter()
                        .find(|(k, _)| *k == key(field))
                        .map(|(_, v)| v.clone())
                        .unwrap_or(PhpValue::Null),
                    _ => PhpValue::Null,
                }
            };
            let ptype = match &name {
                PhpKey::Int(n) => n.to_string().into_bytes(),
                PhpKey::Str(t) => t.clone(),
            };
            let slug = [b"edit.php?post_type=".as_slice(), &ptype].concat();
            self.d.admin_menu.add_submenu_page(
                &show_in_menu,
                &of("labels", "name"),
                &of("labels", "all_items"),
                &of("cap", "edit_posts"),
                &slug,
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_key_follows_php() {
        assert_eq!(array_key(b"12"), PhpKey::Int(12));
        assert_eq!(array_key(b"0"), PhpKey::Int(0));
        assert_eq!(array_key(b"012"), PhpKey::Str(b"012".to_vec()));
        assert_eq!(array_key(b"-3"), PhpKey::Int(-3));
        assert_eq!(array_key(b"x"), PhpKey::Str(b"x".to_vec()));
    }
}

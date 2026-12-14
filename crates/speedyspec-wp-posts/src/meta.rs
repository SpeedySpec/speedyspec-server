//! The rule behind post.php's meta wrappers (7.2-RC2): `add_post_meta()`, `update_post_meta()` and
//! `delete_post_meta()` write to the post a revision belongs to, through `wp_is_post_revision()` (revision.php) and
//! `wp_get_post_revision()`. The metadata itself is the meta area's: the adapter hands it the target.

use speedyspec_wp_posts_contracts::{Post, PostId};

/// `wp_is_post_revision( $post )` for a post already loaded: `(int) $post->post_parent` when the post is a
/// revision (`0` for a revision with no parent, which PHP reads as false), `None` (false) for any other post.
pub fn is_post_revision(post: &Post) -> Option<PostId> {
    (post.post_type.as_str() == "revision").then(|| post.parent.id().unwrap_or(PostId(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_wp_posts_contracts::PostTypeName;

    fn post(post_type: &str, parent: u64) -> Post {
        Post {
            id: PostId(2),
            parent: PostId(parent).into(),
            post_type: PostTypeName::new(post_type),
            ..Post::default()
        }
    }

    #[test]
    fn a_revision_names_its_parent() {
        assert_eq!(is_post_revision(&post("revision", 1)), Some(PostId(1)));
    }

    #[test]
    fn an_orphan_revision_names_parent_zero() {
        assert_eq!(is_post_revision(&post("revision", 0)), Some(PostId(0)));
    }

    #[test]
    fn other_posts_are_not_revisions() {
        assert_eq!(is_post_revision(&post("post", 1)), None);
        assert_eq!(is_post_revision(&post("Revision", 1)), None);
    }
}

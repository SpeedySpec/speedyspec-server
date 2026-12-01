//! `wp_random_content_flush_rewrite_rules_for_post( $post_id, $post, $update, $post_before )` (L1874): the rewrite
//! rules flushed when a top-level page, or a post whose permalinks share the random base, takes the random base's
//! slug (or had it, on `wp_after_insert_post`).

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::QueryError;

use super::RandomContentApi;
use crate::php::cast::int_cast;
use crate::php::sprintf::sprintf;
use crate::php::{identical, string, string_arg};

/// The function, as `__FUNCTION__` names it in its notices.
const FUNCTION: &str = "wp_random_content_flush_rewrite_rules_for_post";

/// The notices' messages before `__()` (L1888, L1906) and their first argument.
const NOT_A_POST: (&str, &[u8]) = (
    "The %1$s argument must be a %2$s object.",
    b"<code>$post</code>",
);
const NOT_A_POST_OR_NULL: (&str, &[u8]) = (
    "The %1$s argument must be a %2$s object or null.",
    b"<code>$post_before</code>",
);

impl RandomContentApi {
    /// `wp_random_content_flush_rewrite_rules_for_post( $post_id, $post, $update, $post_before )` (L1874): `$post`
    /// looked up by a positive `$post_id` where it is null; anything but a `WP_Post` a notice; on
    /// `wp_after_insert_post` the post before it too (anything but a `WP_Post` or null a notice); then, with pretty
    /// permalinks and the redirect enabled, `flush_rewrite_rules( false )` for the first page whose slug is the random
    /// base and that is a top-level page, or a post whose permalinks share the base. `$update` is not read.
    pub fn flush_rewrite_rules_for_post(
        &self,
        post_id: &PhpValue,
        post: &PhpValue,
        update: &PhpValue,
        post_before: &PhpValue,
    ) -> Result<(), QueryError> {
        let _ = update;
        let ports = self.runner.parser().ports();
        let objects = &*ports.objects;
        let mut post = post.clone();
        // Only look up a real ID: get_post() falls back to the global post for an empty value.
        if matches!(post, PhpValue::Null) && int_cast(post_id) > 0 {
            post = ports.posts.get_post(&PhpValue::Int(int_cast(post_id)))?;
        }
        if !objects.instance_of(&post, "WP_Post") {
            return self.doing_it_wrong(NOT_A_POST);
        }
        let mut pages = vec![post];
        // Only wp_after_insert_post passes the previous post object, which matters when it was renamed or moved.
        let action = self.runner.ports().registry_hooks.query_current_action();
        if identical(&action, &string("wp_after_insert_post")) {
            if objects.instance_of(post_before, "WP_Post") {
                pages.push(post_before.clone());
            } else if !matches!(post_before, PhpValue::Null) {
                self.doing_it_wrong(NOT_A_POST_OR_NULL)?;
            }
        }
        let rewrite = &*self.ports.rewrite;
        if !rewrite.using_permalinks()? || !self.redirect_enabled()? {
            return Ok(());
        }
        let parser = self.runner.parser();
        for page in &pages {
            let read = |name: &[u8]| parser.property_of(page, name);
            if identical(&PhpValue::Str(rewrite.random_base()?), &read(b"post_name")?)
                && ((identical(&read(b"post_type")?, &string("page"))
                    && int_cast(&read(b"post_parent")?) == 0)
                    || (identical(&read(b"post_type")?, &string("post"))
                        && rewrite.post_permalinks_share_random_base()?))
            {
                return rewrite.flush_rewrite_rules(false);
            }
        }
        Ok(())
    }

    /// `_doing_it_wrong( __FUNCTION__, sprintf( __( $text ), $argument, '<code>WP_Post</code>' ), '7.2.0' )`.
    fn doing_it_wrong(&self, (text, argument): (&str, &[u8])) -> Result<(), QueryError> {
        let translated = self.runner.translate(text)?;
        let format = string_arg(self.runner.strings(), "sprintf", 1, "format", &translated)?;
        let message = sprintf(&format, &[argument, b"<code>WP_Post</code>"])?;
        self.runner
            .ports()
            .notices
            .doing_it_wrong(FUNCTION, &message, "7.2.0");
        Ok(())
    }
}

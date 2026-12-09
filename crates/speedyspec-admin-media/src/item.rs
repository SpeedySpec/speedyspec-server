//! `wp_admin_media_item()`: an uploaded attachment's item, as `async-upload.php?fetch=3` prints it after an upload of
//! Upload New Media, as data ([`media_item`]).
//!
//! Pattern: Transaction Script (`media_item`, after the reference function), over `Posts`, `Uploads` and the
//! content helpers.

use speedyspec_admin::redirect_target;
use speedyspec_admin_content::errors::port_failed;
use speedyspec_admin_content::{ContentPorts, TextRedirects};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_media_contracts::Uploads;
use speedyspec_wp_posts_contracts::{Filter, PostId, PostRef, Posts};

/// `wp_basename( $path )`: the last segment, `/` and `\` both separators, trailing ones ignored.
pub(crate) fn wp_basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    match trimmed.rfind(['/', '\\']) {
        Some(at) => &trimmed[at + 1..],
        None => trimmed,
    }
}

/// `wp_admin_media_item( $attachment_id )`: `{id, title, filename, thumbnail, edit, success, url}`. The title is
/// the post's (its file's name without one), cut to 60 characters; the title and file name are what
/// `async-upload.php` prints escaped, as text. `edit` is the Edit link's target for a user who may edit the
/// attachment (`wp_admin_redirect_target()` of `get_edit_post_link( $id, 'raw' )`, the Media Library as its
/// fallback), else null, and then `success` is "Success".
pub(crate) fn media_item(
    p: &ContentPorts,
    posts: &dyn Posts,
    uploads: &dyn Uploads,
    user: Option<u64>,
    id: u64,
) -> Result<Value, AdminError> {
    let h = p.helpers.as_ref();
    let post = posts
        .get(PostRef::Id(PostId(id)), Filter::Raw)
        .or_else(|_| port_failed(p))?;
    let file = uploads
        .attached_file(id)
        .or_else(|_| port_failed(p))?
        .unwrap_or_default();
    let thumbnail = uploads
        .image_src(id, "thumbnail", true)
        .or_else(|_| port_failed(p))?;

    // As async-upload.php: the title should never be empty, but the file name is used without one.
    let title = post
        .map(|post| String::from_utf8_lossy(&post.title).into_owned())
        .filter(|title| !title.is_empty() && title != "0")
        .unwrap_or_else(|| wp_basename(&file).to_owned());

    let php_id = i64::try_from(id).unwrap_or(i64::MAX);
    let edit = if p.identity.can(user, "edit_post", &[Value::Int(php_id)]) {
        // `(string) get_edit_post_link()`: none is `''`, which gives the fallback.
        let link = h.edit_post_link(id, "raw").unwrap_or_default();
        let target = redirect_target(&link, &h.admin_url("upload.php"), &TextRedirects(h));
        let path = target.redirect.or(target.location).unwrap_or_default();
        Value::map([
            ("path", Value::from(path)),
            (
                "label",
                Value::from(h.translate_with_context("Edit", "media item")),
            ),
        ])
    } else {
        Value::Null
    };
    let success = if edit == Value::Null {
        Value::from(h.translate_with_context("Success", "media item"))
    } else {
        Value::Null
    };

    // What async-upload.php prints escaped, as text.
    let text = |value: &str| h.entity_decode(&h.esc_html(value));
    let url = uploads
        .url(id)
        .or_else(|_| port_failed(p))?
        .unwrap_or_default();

    Ok(Value::map([
        ("id", Value::Int(php_id)),
        (
            "title",
            Value::from(text(&h.html_excerpt(&title, 60, "&hellip;"))),
        ),
        ("filename", Value::from(text(wp_basename(&file)))),
        (
            "thumbnail",
            thumbnail.map_or(Value::Null, |src| {
                Value::map([("src", Value::from(h.esc_url_raw(&src)))])
            }),
        ),
        ("edit", edit),
        ("success", success),
        ("url", Value::from(h.esc_url_raw(&url))),
    ]))
}

#[cfg(test)]
mod tests {
    use super::wp_basename;

    #[test]
    fn basenames_as_wordpress_reads_them() {
        assert_eq!(wp_basename("/srv/uploads/2026/12/a.jpg"), "a.jpg");
        assert_eq!(wp_basename("C:\\uploads\\b.png"), "b.png");
        assert_eq!(wp_basename("/srv/uploads/dir/"), "dir");
        assert_eq!(wp_basename("plain.gif"), "plain.gif");
        assert_eq!(wp_basename(""), "");
        assert_eq!(wp_basename("/srv/uploads/été.png"), "été.png");
    }
}

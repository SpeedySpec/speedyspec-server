//! What the routes read of a registered post type.

use speedyspec_admin_content::PostTypeInfo;

/// The capability `info` names for `cap` (`$post_type_object->cap->edit_posts`): the type's own, else the one WordPress
/// would have named when the type maps no capabilities itself.
pub(crate) fn cap(info: &PostTypeInfo, cap: &str) -> String {
    info.caps
        .get(cap)
        .cloned()
        .unwrap_or_else(|| cap.to_owned())
}

//! The controller's permission callbacks: `check_dashboard()` (every route but Quick Draft, for the requested context)
//! and `create_quick_draft_permissions_check()`, in the reference's order.

use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::{forbidden, not_logged_in};
use speedyspec_admin_contracts::{AdminContext, AdminError, AdminPath};
use speedyspec_admin_shell::errors::error;

/// `_wp_admin_area_exists( $context )`: the network and user admins exist only on a multisite.
fn area_exists(p: &ContentPorts, context: AdminContext) -> bool {
    context == AdminContext::Site || p.multisite
}

/// `_wp_admin_area_path( 'index.php', $context )`: the context's Dashboard page.
fn dashboard_page_path(context: AdminContext) -> &'static str {
    match context {
        AdminContext::Site => "index.php",
        AdminContext::Network => "network/index.php",
        AdminContext::User => "user/index.php",
    }
}

/// `check_dashboard( $context )`: 401 `rest_not_logged_in` when signed out; 404 `rest_admin_page_not_found` when the
/// context's admin does not exist or its Dashboard page is not registered; 403 `rest_forbidden` when the user lacks
/// the page's capability (`_wp_admin_page_capability()`).
pub fn check_dashboard(
    p: &ContentPorts,
    user: Option<u64>,
    context: AdminContext,
) -> Result<(), AdminError> {
    if user.is_none() {
        return Err(not_logged_in(p));
    }
    let page = if area_exists(p, context) {
        AdminPath::new(dashboard_page_path(context))
            .ok()
            .and_then(|path| p.pages.get(&path))
    } else {
        None
    };
    let Some(page) = page else {
        return Err(error(
            "rest_admin_page_not_found",
            p.helpers.translate("The admin page does not exist."),
            404,
        ));
    };
    if !p.identity.can(user, &p.helpers.page_capability(&page), &[]) {
        return Err(forbidden(
            p,
            "Sorry, you are not allowed to access this page.",
        ));
    }
    Ok(())
}

/// `create_quick_draft_permissions_check()`: the site Dashboard ([`check_dashboard`]), then the `post` type's
/// `create_posts` (403 `rest_cannot_create`). The reference reads `get_post_type_object( 'post' )->cap->create_posts`
/// with no guard: a type or capability that is not there asks for the empty capability, which nobody has.
pub fn check_quick_draft(p: &ContentPorts, user: Option<u64>) -> Result<(), AdminError> {
    check_dashboard(p, user, AdminContext::Site)?;
    let create_posts = p
        .helpers
        .post_type_cap("post", "create_posts")
        .unwrap_or_default();
    if !p.identity.can(user, &create_posts, &[]) {
        return Err(error(
            "rest_cannot_create",
            p.helpers
                .translate("Sorry, you are not allowed to create posts as this user."),
            403,
        ));
    }
    Ok(())
}

//! The contract ids of the registered pages a user can open (`WP_REST_Admin_Session_Controller::get_page_components()`).
//!
//! The detached admin's proxy serves a page's component files only to users whose list holds the page's component,
//! and its parts' files to users whose list holds the part. On multisite the list is the union over the user's sites
//! (at most [`MAX_OTHER_SITES`] besides the current one); super admins get every page.

use std::sync::LazyLock;

use regex::Regex;
use speedyspec_admin_contracts::AdminPage;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::UserId;

use crate::ShellPorts;

/// Most sites besides the current one whose capabilities are looked at for a user.
pub const MAX_OTHER_SITES: usize = 50;

/// Core's meta capabilities that are only meaningful for one object: checked without an object they are never
/// granted, so a page requiring one is skipped.
pub const OBJECT_META_CAPS: [&str; 24] = [
    "edit_post",
    "edit_page",
    "read_post",
    "read_page",
    "delete_post",
    "delete_page",
    "publish_post",
    "edit_post_meta",
    "delete_post_meta",
    "add_post_meta",
    "edit_comment_meta",
    "delete_comment_meta",
    "add_comment_meta",
    "edit_term_meta",
    "delete_term_meta",
    "add_term_meta",
    "edit_user_meta",
    "delete_user_meta",
    "add_user_meta",
    "edit_comment",
    "edit_term",
    "delete_term",
    "assign_term",
    "edit_block_binding",
];

/// `WP_Admin_Page_Registry::CONTRACT_ID`: ids that name files in the admin site.
static CONTRACT_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]*/[a-z0-9][a-z0-9-]*\z").expect("valid"));

/// The network and user admins' pages, which exist only on multisite.
static NETWORK_OR_USER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(network|user)/").expect("valid"));

/// `get_page_components()` for `user`: de-duplicated contract ids, sorted.
pub fn page_components(ports: &ShellPorts, user: UserId) -> Vec<String> {
    let meta_caps = ports.helpers.post_type_meta_caps();
    let pages: Vec<AdminPage> = ports
        .pages
        .pages()
        .into_iter()
        .filter(|page| ports.multisite || !NETWORK_OR_USER.is_match(page.path.as_str()))
        .filter(|page| CONTRACT_ID.is_match(page.component.as_str()))
        .filter(|page| !OBJECT_META_CAPS.contains(&page.capability.as_str()))
        // Post type capabilities such as `edit_product` map to the object meta capabilities too.
        .filter(|page| !meta_caps.contains(&page.capability))
        .collect();
    let mut every: Vec<String> = Vec::new();
    for page in &pages {
        merge(&mut every, contracts_of(page));
    }
    let mut components = if ports.multisite && is_super_admin(ports, user) {
        every.clone()
    } else {
        let mut components = allowed_components(ports, &pages, user);
        if ports.multisite {
            other_sites(ports, &pages, user, every.len(), &mut components);
        }
        components
    };
    components.sort();
    components.dedup();
    components
}

/// Adds the components allowed on the user's other sites, at most [`MAX_OTHER_SITES`] of them, stopping once every
/// page is allowed. Without the sites or the current blog to tell them apart, there are none to look at.
fn other_sites(
    ports: &ShellPorts,
    pages: &[AdminPage],
    user: UserId,
    every: usize,
    components: &mut Vec<String>,
) {
    let (Some(sites), Some(user_sites)) = (&ports.sites, &ports.user_sites) else {
        return;
    };
    let Ok(current) = user_sites.current_blog_id() else {
        return;
    };
    let mut looked = 0;
    for site in sites.blogs_of_user(user) {
        if components.len() >= every || looked >= MAX_OTHER_SITES {
            break;
        }
        if site.id == current {
            continue;
        }
        looked += 1;
        sites.switch_to(site.id);
        let allowed = allowed_components(ports, pages, user);
        sites.restore();
        merge(components, allowed);
    }
}

fn is_super_admin(ports: &ShellPorts, user: UserId) -> bool {
    ports
        .capabilities
        .as_ref()
        .is_some_and(|c| c.is_super_admin(&PhpValue::Int(user.0)).unwrap_or(false))
}

/// The components of `pages` whose capability `user` holds on the current site, pages without a capability callback
/// first (`_wp_admin_pages_static_first()`); a page whose contracts are all listed already is not checked.
fn allowed_components(ports: &ShellPorts, pages: &[AdminPage], user: UserId) -> Vec<String> {
    let user = u64::try_from(user.0).ok();
    let (plain, filtered): (Vec<&AdminPage>, Vec<&AdminPage>) = pages
        .iter()
        .partition(|page| page.capability_filter.is_none());
    let mut components = Vec::new();
    for page in plain.into_iter().chain(filtered) {
        let contracts = contracts_of(page);
        if contracts.iter().all(|c| components.contains(c)) {
            continue;
        }
        if ports.identity.can(user, &page_capability(page), &[]) {
            merge(&mut components, contracts);
        }
    }
    components
}

/// `_wp_admin_page_capability()`: the capability, through the page's capability callback.
pub(crate) fn page_capability(page: &AdminPage) -> String {
    match &page.capability_filter {
        Some(filter) => filter.capability(&page.capability),
        None => page.capability.clone(),
    }
}

/// A page's component, then its parts.
fn contracts_of(page: &AdminPage) -> Vec<String> {
    std::iter::once(page.component.as_str().to_owned())
        .chain(
            page.parts
                .iter()
                .map(|part| part.as_str().to_owned())
                .filter(|part| CONTRACT_ID.is_match(part)),
        )
        .collect()
}

/// `array_unique( array_merge( $into, $more ) )`, keeping the first of each.
fn merge(into: &mut Vec<String>, more: Vec<String>) {
    for item in more {
        if !into.contains(&item) {
            into.push(item);
        }
    }
}

//! An API token's scopes across the member boundary (I-1).
//!
//! A token's scope names admin route patterns, an access and the blogs it reaches. On the hub, `sites/{n}/` names a
//! hub blog or a member by one id, `n`, and `sites` lists to a token exactly the ids its scopes' `blogs` reach. So a
//! token request to `sites/{n}/…` is held to the scopes with `n` as the blog ([`admit_allows`]), and to the route it
//! will be served by where the hub knows it. Past the hub, the member's own routes hold it to the scopes again, with
//! the scopes the hub carries ([`carried_scopes`]): the ones that reach `n`, which reach every blog of the member
//! (they are all under `sites/{n}/`), with the same routes and access. So nothing a token may call widens across the
//! boundary.

use speedyspec_wp_tokens_contracts::{BlogScope, TokenAccess, TokenScope, scopes_allow};

/// Whether `scope` reaches `target` (a hub blog or member id).
fn reaches(scope: &TokenScope, target: u64) -> bool {
    match &scope.blogs {
        BlogScope::All => true,
        BlogScope::Only(ids) => ids.contains(&target),
    }
}

/// Whether `scopes` let a token request reach `target` (the `n` of `sites/{n}/`): for the admin route `route` (a write
/// call if `write`) when the hub knows the route it will be served by, else for some route of a scope that reaches
/// `target` with the access the call needs (the route is checked where it is served).
pub fn admit_allows(scopes: &[TokenScope], route: Option<&str>, write: bool, target: u64) -> bool {
    match route {
        Some(route) => scopes_allow(scopes, route, write, target),
        None => scopes
            .iter()
            .any(|scope| reaches(scope, target) && (!write || scope.access == TokenAccess::Write)),
    }
}

/// The scopes the hub carries to member `member` in its assertion: each that reaches the member, for every blog of
/// the member, with its routes and access unchanged.
pub fn carried_scopes(scopes: &[TokenScope], member: u64) -> Vec<TokenScope> {
    scopes
        .iter()
        .filter(|scope| reaches(scope, member))
        .map(|scope| TokenScope {
            routes: scope.routes.clone(),
            access: scope.access,
            blogs: BlogScope::All,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(routes: &[&str], access: TokenAccess, blogs: BlogScope) -> TokenScope {
        TokenScope::new(
            routes.iter().map(|r| (*r).to_owned()).collect(),
            access,
            blogs,
        )
        .unwrap()
    }

    #[test]
    fn a_known_route_is_held_to_its_scope_on_the_target() {
        let scopes = [scope(
            &["ss-admin-api/settings-*"],
            TokenAccess::Read,
            BlogScope::Only(vec![1, 5]),
        )];
        assert!(admit_allows(
            &scopes,
            Some("ss-admin-api/settings-general"),
            false,
            5
        ));
        assert!(!admit_allows(
            &scopes,
            Some("ss-admin-api/settings-general"),
            false,
            7
        ));
        assert!(!admit_allows(
            &scopes,
            Some("ss-admin-api/settings-general"),
            true,
            5
        ));
        assert!(!admit_allows(
            &scopes,
            Some("ss-admin-api/users-list"),
            false,
            5
        ));
    }

    #[test]
    fn an_unknown_route_needs_a_scope_reaching_the_target_with_the_access() {
        let scopes = [scope(
            &["ss-admin-api/*"],
            TokenAccess::Read,
            BlogScope::Only(vec![5]),
        )];
        assert!(admit_allows(&scopes, None, false, 5));
        assert!(!admit_allows(&scopes, None, true, 5));
        assert!(!admit_allows(&scopes, None, false, 7));
        assert!(!admit_allows(&[], None, false, 5));
    }

    #[test]
    fn the_carried_scopes_are_those_reaching_the_member_for_all_its_blogs() {
        let scopes = [
            scope(
                &["ss-admin-api/settings-*"],
                TokenAccess::Write,
                BlogScope::Only(vec![1, 7]),
            ),
            scope(
                &["ss-admin-api/users-*"],
                TokenAccess::Read,
                BlogScope::Only(vec![5]),
            ),
            scope(&["ss-admin-api/router"], TokenAccess::Read, BlogScope::All),
        ];
        assert_eq!(
            carried_scopes(&scopes, 7),
            [
                scope(
                    &["ss-admin-api/settings-*"],
                    TokenAccess::Write,
                    BlogScope::All
                ),
                scope(&["ss-admin-api/router"], TokenAccess::Read, BlogScope::All),
            ]
        );
        assert!(carried_scopes(&scopes[..2], 9).is_empty());
    }
}

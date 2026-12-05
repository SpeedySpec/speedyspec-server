//! The consumers' keys this crate binds its adapters at: posts' is copied (the posts contracts don't name it), so it
//! must stay the one posts-php binds; query's is the query contracts' own constant.

#[test]
fn post_users_key_is_the_one_posts_binds() {
    assert_eq!(
        speedyspec_wp_users_php::POST_USERS,
        speedyspec_wp_posts_php::USERS
    );
}

/// The write ports' twins are declared at the contracts' keys, so a PHP object bound there is the port.
#[test]
fn write_keys_are_the_contracts() {
    use speedyspec_wp_users_contracts as c;
    assert_eq!(
        speedyspec_wp_users_php::WRITE_KEYS,
        [
            c::USER_WRITES,
            c::PASSWORD_SETTER,
            c::PASSWORDS,
            c::MAILER,
            c::LINKS,
            c::USER_POSTS,
            c::LOCALES,
            c::URLS,
            c::ERROR_OBJECTS,
            c::REQUEST_VALUES,
            c::ADMIN_NOTICES,
            c::META_REGISTRATION,
            c::AUTH_COOKIE_REFRESH,
            c::NEW_USER_NOTIFICATION,
        ]
    );
    for key in speedyspec_wp_users_php::WRITE_KEYS {
        assert!(key.starts_with("SpeedySpec\\WpUsers\\"), "{key}");
    }
}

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

/// The keys' and nonces' twins are declared at the contracts' keys, so a PHP object bound there is the port.
#[test]
fn keys_keys_are_the_contracts() {
    use speedyspec_wp_users_contracts as c;
    assert_eq!(
        speedyspec_wp_users_php::KEYS_KEYS,
        [
            c::SALT_SOURCE,
            c::KEYED_HASHER,
            c::NONCE_TICK,
            c::NONCE_CREATOR,
            c::NONCE_VERIFIER,
            c::ADMIN_REFERER_CHECK,
            c::AJAX_REFERER_CHECK,
            c::SESSION_TOKEN_SOURCE,
            c::HASH_HMAC,
            c::REDIRECTS,
            c::DIE,
        ]
    );
}

/// The area finds the Secrets API's store at the key the Secrets area binds it.
#[test]
fn secrets_store_key_is_the_secrets_contracts() {
    assert_eq!(
        speedyspec_wp_users_php::SECRETS_STORE_KEY,
        speedyspec_secrets_contracts::SECRETS_STORE
    );
    assert_eq!(
        speedyspec_wp_users_php::SECRETS_STORE_KEY,
        "SpeedySpec\\Secrets\\SecretsStore"
    );
}

#[test]
fn auth_keys_are_the_contracts() {
    use speedyspec_wp_users_contracts as c;
    assert_eq!(
        speedyspec_wp_users_php::AUTH_KEYS,
        [
            c::AUTHENTICATOR,
            c::LOGOUT,
            c::AUTH_COOKIE_VALIDATOR,
            c::AUTH_COOKIE_GENERATOR,
            c::AUTH_COOKIE_PARSER,
            c::AUTH_COOKIE_SETTER,
            c::AUTH_COOKIE_CLEARER,
            c::AUTH_REDIRECT,
            c::RESPONSE_COOKIES,
            c::APPLICATION_PASSWORD_LOOKUP,
            c::SESSION_MANAGER,
            c::AUTHENTICATION,
            c::USER_SESSIONS,
        ]
    );
}

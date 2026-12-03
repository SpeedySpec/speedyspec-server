//! The consumers' keys this crate binds its adapters at: posts' is copied (the posts contracts don't name it), so it
//! must stay the one posts-php binds; query's is the query contracts' own constant.

#[test]
fn post_users_key_is_the_one_posts_binds() {
    assert_eq!(
        speedyspec_wp_users_php::POST_USERS,
        speedyspec_wp_posts_php::USERS
    );
}

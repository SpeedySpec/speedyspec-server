//! The native functions behind user.php's counting functions (WordPress 7.2-RC2), each calling the `UserCounts`
//! bound at `USER_COUNTS`.

use speedyspec_php_ext::Value;

use crate::native::{Native, R, a, back, port_error, rust};
use crate::shared;

/// `count_users( $strategy, $site_id )` (user.php L1384-L1494).
fn count_users(args: &[Value]) -> R {
    let answer = shared()?
        .counts
        .count_users(&rust(&a(args, 0))?, &rust(&a(args, 1))?)
        .map_err(port_error)?;
    back(&answer)
}

/// `get_user_count( $network_id )` (L1508-L1522).
fn get_user_count(args: &[Value]) -> R {
    Ok(Value::Int(
        shared()?
            .counts
            .get_user_count(&rust(&a(args, 0))?)
            .map_err(port_error)?,
    ))
}

/// `wp_is_large_user_count( $network_id )` (L1613-L1638).
fn is_large_user_count(args: &[Value]) -> R {
    shared()?
        .counts
        .is_large_user_count(&rust(&a(args, 0))?)
        .map_err(port_error)
}

/// `wp_maybe_update_user_counts( $network_id )` (L1532-L1552).
fn maybe_update_user_counts(args: &[Value]) -> R {
    shared()?
        .counts
        .maybe_update_user_counts(&rust(&a(args, 0))?)
        .map_err(port_error)
}

/// `wp_update_user_counts( $network_id )` (L1563-L1586).
fn update_user_counts(args: &[Value]) -> R {
    Ok(Value::Bool(
        shared()?
            .counts
            .update_user_counts(&rust(&a(args, 0))?)
            .map_err(port_error)?,
    ))
}

/// `wp_schedule_update_user_counts()` (L1593-L1601).
fn schedule_update_user_counts(_args: &[Value]) -> R {
    shared()?
        .counts
        .schedule_update_user_counts()
        .map_err(port_error)?;
    Ok(Value::Null)
}

/// `wp_get_users_with_no_role( $site_id )` (L3785-L3815).
fn users_with_no_role(args: &[Value]) -> R {
    back(
        &shared()?
            .counts
            .users_with_no_role(&rust(&a(args, 0))?)
            .map_err(port_error)?,
    )
}

/// `count_user_posts( $userid, $post_type, $public_only )` (L616-L646).
fn count_user_posts(args: &[Value]) -> R {
    shared()?
        .counts
        .count_user_posts(
            &rust(&a(args, 0))?,
            &rust(&a(args, 1))?,
            &rust(&a(args, 2))?,
        )
        .map_err(port_error)
}

/// `count_many_users_posts( $users, $post_type, $public_only )` (L661-L713).
fn count_many_users_posts(args: &[Value]) -> R {
    shared()?
        .counts
        .count_many_users_posts(
            &rust(&a(args, 0))?,
            &rust(&a(args, 1))?,
            &rust(&a(args, 2))?,
        )
        .map_err(port_error)
}

pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("count_users", count_users),
    ("get_user_count", get_user_count),
    ("wp_is_large_user_count", is_large_user_count),
    ("wp_maybe_update_user_counts", maybe_update_user_counts),
    ("wp_update_user_counts", update_user_counts),
    (
        "wp_schedule_update_user_counts",
        schedule_update_user_counts,
    ),
    ("wp_get_users_with_no_role", users_with_no_role),
    ("count_user_posts", count_user_posts),
    ("count_many_users_posts", count_many_users_posts),
];

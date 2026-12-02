//! `remove_user_from_blog()`'s author reassignment (ms-functions.php L296-L310, Table Data Gateway): WordPress's
//! statements through the `wpdb` port, then each moved post's and link's cache cleaned.

use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpValue, Wpdb};
use speedyspec_wp_users_contracts::{CacheCleaners, UserError};

fn failed(e: WpDbError) -> Result<(), UserError> {
    match e {
        WpDbError::Hook(hook) => {
            let message = hook.message.clone();
            // The `From` conversion keeps the failure in `wpdb`'s side channel for the PHP bridge.
            let _: WpDbError = hook.into();
            Err(UserError::Hook(message))
        }
        _ => Ok(()),
    }
}

/// `$wpdb->get_col( $sql )`'s values as ints.
fn column(wpdb: &dyn Wpdb, template: &str, id: i64) -> Result<Vec<i64>, UserError> {
    let Some(sql) = wpdb.prepare(Some(template.as_bytes()), &[WpValue::Int(id)]) else {
        return Ok(Vec::new());
    };
    match wpdb.query_bytes(&sql) {
        Ok(QueryOutcome::Rows(rows)) => Ok(rows
            .iter()
            .filter_map(|row| row.fields.first())
            .filter_map(|(_, v)| v.as_ref())
            .filter_map(|b| std::str::from_utf8(b).ok()?.parse().ok())
            .collect()),
        Ok(_) => Ok(Vec::new()),
        Err(e) => failed(e).map(|()| Vec::new()),
    }
}

fn update(wpdb: &dyn Wpdb, template: &str, to: i64, from: i64) -> Result<(), UserError> {
    let Some(sql) = wpdb.prepare(
        Some(template.as_bytes()),
        &[WpValue::Int(to), WpValue::Int(from)],
    ) else {
        return Ok(());
    };
    match wpdb.query_bytes(&sql) {
        Ok(_) => Ok(()),
        Err(e) => failed(e),
    }
}

/// Moves `from`'s posts and links to `to`: both `SELECT`s first, then each `UPDATE` with its cleaner walk, as
/// WordPress orders them.
pub fn reassign_author(
    from: i64,
    to: i64,
    wpdb: &dyn Wpdb,
    cleaners: &dyn CacheCleaners,
) -> Result<(), UserError> {
    let posts = wpdb.table_name("posts");
    let links = wpdb.table_name("links");
    let post_ids = column(
        wpdb,
        &format!("SELECT ID FROM {posts} WHERE post_author = %d"),
        from,
    )?;
    let link_ids = column(
        wpdb,
        &format!("SELECT link_id FROM {links} WHERE link_owner = %d"),
        from,
    )?;
    if !post_ids.is_empty() {
        update(
            wpdb,
            &format!("UPDATE {posts} SET post_author = %d WHERE post_author = %d"),
            to,
            from,
        )?;
        for id in post_ids {
            cleaners.clean_post_cache(id)?;
        }
    }
    if !link_ids.is_empty() {
        update(
            wpdb,
            &format!("UPDATE {links} SET link_owner = %d WHERE link_owner = %d"),
            to,
            from,
        )?;
        for id in link_ids {
            cleaners.clean_bookmark_cache(id)?;
        }
    }
    Ok(())
}

//! `wp_delete_user()` and `get_editable_roles()` (wp-admin/includes/user.php L274-L287, L351-L472).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{to_php_int, to_php_string};
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpValue, take_hook_error};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaId, MetaType};
use speedyspec_wp_users_contracts::{UserError, UserId};

use super::{UserWriteSteps, UserWritingPorts, action, filter};
use crate::php::{hv, is_numeric, pv, truthy};

/// A `wpdb` failure: a hook's is surfaced, anything else is the empty answer, as `$wpdb` gives it.
fn db(result: Result<QueryOutcome, WpDbError>) -> Result<Vec<PhpValue>, UserError> {
    let hooked = take_hook_error();
    match (result, hooked) {
        (Err(WpDbError::Hook(e)), _) | (_, Some(e)) => Err(UserError::Hook(e.message)),
        (Ok(QueryOutcome::Rows(rows)), None) => Ok(rows
            .iter()
            .filter_map(|row| row.fields.first())
            .filter_map(|(_, v)| v.as_ref().map(|b| PhpValue::Str(b.clone())))
            .collect()),
        _ => Ok(Vec::new()),
    }
}

/// `$wpdb->get_col( $wpdb->prepare( $template, $id ) )`: the first column, as strings.
fn get_col(ports: &UserWritingPorts, template: &str, id: i64) -> Result<Vec<PhpValue>, UserError> {
    match ports
        .wpdb
        .prepare(Some(template.as_bytes()), &[WpValue::Int(id)])
    {
        Some(sql) => db(ports.wpdb.query_bytes(&sql)),
        None => Ok(Vec::new()),
    }
}

/// `$wpdb->update( $table, array( $column => $to ), array( $column => $from ) )`, no formats.
fn reassign_column(
    ports: &UserWritingPorts,
    table: &str,
    column: &str,
    to: i64,
    from: i64,
) -> Result<(), UserError> {
    let result = ports.wpdb.update(
        table,
        &[(column.to_string(), WpValue::Int(to))],
        &[(column.to_string(), WpValue::Int(from))],
        None,
        None,
    );
    match (result, take_hook_error()) {
        (Err(WpDbError::Hook(e)), _) | (_, Some(e)) => Err(UserError::Hook(e.message)),
        _ => Ok(()),
    }
}

/// `get_editable_roles()`: `wp_roles()->roles` through the `editable_roles` filter.
pub fn editable_roles(
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<HookValue, UserError> {
    let roles = steps.roles()?;
    filter(&ports.read, "editable_roles", roles, vec![])
}

/// `wp_delete_user( $id, $reassign )`: `false` for an id `is_numeric()` refuses or a user that doesn't exist;
/// otherwise the posts and links deleted or reassigned, then (single site) the meta and the row, or (multisite)
/// `remove_user_from_blog()` only, the caches cleaned, and `true`.
pub fn delete_user(
    id: &PhpValue,
    reassign: &PhpValue,
    steps: &dyn UserWriteSteps,
    ports: &UserWritingPorts,
) -> Result<bool, UserError> {
    let read = &ports.read;
    if !is_numeric(id) {
        return Ok(false);
    }
    let id = to_php_int(id);
    let user = steps.new_user(id)?;
    if !steps.exists(&user)? {
        return Ok(false);
    }
    let reassign = match reassign {
        PhpValue::Str(s) if s == b"novalue" => None,
        PhpValue::Null => None,
        other => Some(to_php_int(other)),
    };
    let reassign_hv = reassign.map_or(HookValue::Null, HookValue::Int);
    action(
        read,
        "delete_user",
        vec![HookValue::Int(id), reassign_hv.clone(), user.clone()],
    )?;
    let posts = ports.wpdb.table_name("posts");
    let links = ports.wpdb.table_name("links");
    match reassign {
        None => {
            let mut types: Vec<PhpValue> = Vec::new();
            for post_type in ports.user_posts.post_types()? {
                let with_user = &post_type.delete_with_user;
                if truthy(&hv(with_user))
                    || matches!(with_user, PhpValue::Null) && post_type.supports_author
                {
                    types.push(PhpValue::Str(post_type.name));
                }
            }
            let list = PhpValue::Array(
                types
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| (speedyspec_php_serialize::PhpKey::Int(i as i64), v))
                    .collect(),
            );
            let types = filter(
                read,
                "post_types_to_delete_with_user",
                hv(&list),
                vec![HookValue::Int(id)],
            )?;
            let names: Vec<Vec<u8>> = match pv(&types) {
                Some(PhpValue::Array(items)) => {
                    items.iter().map(|(_, v)| to_php_string(v)).collect()
                }
                _ => Vec::new(),
            };
            let joined = names.join(&b"', '"[..]);
            let template = format!(
                "SELECT ID FROM {posts} WHERE post_author = %d AND post_type IN ('{}')",
                String::from_utf8_lossy(&joined)
            );
            for post_id in get_col(ports, &template, id)? {
                ports.user_posts.delete_post(&post_id)?;
            }
            let template = format!("SELECT link_id FROM {links} WHERE link_owner = %d");
            for link_id in get_col(ports, &template, id)? {
                ports.links.delete_link(&link_id)?;
            }
        }
        Some(to) => {
            let template = format!("SELECT ID FROM {posts} WHERE post_author = %d");
            let post_ids = get_col(ports, &template, id)?;
            reassign_column(ports, &posts, "post_author", to, id)?;
            for post_id in post_ids {
                ports.cleaners.clean_post_cache(to_php_int(&post_id))?;
            }
            let template = format!("SELECT link_id FROM {links} WHERE link_owner = %d");
            let link_ids = get_col(ports, &template, id)?;
            reassign_column(ports, &links, "link_owner", to, id)?;
            for link_id in link_ids {
                ports.cleaners.clean_bookmark_cache(to_php_int(&link_id))?;
            }
        }
    }
    if read.sites.is_multisite()? {
        steps.remove_user_from_blog(id, read.sites.current_blog_id()?)?;
    } else {
        let usermeta = ports.wpdb.table_name("usermeta");
        let template = format!("SELECT umeta_id FROM {usermeta} WHERE user_id = %d");
        let meta_type =
            MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))?;
        for mid in get_col(ports, &template, id)? {
            read.meta
                .delete_by_mid(&meta_type, MetaId(to_php_int(&mid).max(0) as u64))
                .map_err(|e| UserError::Hook(e.to_string()))?;
        }
        read.users.delete(UserId(id))?;
    }
    steps.clean_user_cache(&user)?;
    action(
        read,
        "deleted_user",
        vec![HookValue::Int(id), reassign_hv, user],
    )?;
    Ok(true)
}

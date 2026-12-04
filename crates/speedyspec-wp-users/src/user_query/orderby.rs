//! `WP_User_Query::parse_orderby()` (class-wp-user-query.php L993-L1039).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::{UserError, UserQueryState};

use super::vars::{array_values, var};
use super::{UserQueryPorts, UserQuerySteps, parse_id_list};
use crate::values::{entry, key_of};

fn is_str(value: &PhpValue, text: &str) -> bool {
    matches!(value, PhpValue::Str(s) if s == text.as_bytes())
}

/// `implode( "','", array_map( 'esc_sql', $list ) )`.
fn escaped_list(list: &PhpValue, ports: &UserQueryPorts) -> Result<Vec<u8>, UserError> {
    let values = array_values(list, "array_map")?;
    let mut parts = Vec::new();
    for value in values {
        parts.push(to_php_string(&ports.sql.esc_sql(&value)?));
    }
    Ok(parts.join(b"','".as_slice()))
}

/// RC2's body: the `ORDER BY` term for one name, `''` for an unknown one. `post_count` appends its join to
/// `query_from`.
pub(crate) fn parse_orderby(
    state: &mut UserQueryState,
    orderby: &PhpValue,
    meta: &HookValue,
    steps: &dyn UserQuerySteps,
    ports: &UserQueryPorts,
) -> Result<PhpValue, UserError> {
    let clauses = ports.clauses.meta_clauses(meta)?;
    let users = ports.wpdb.table_name("users");
    let usermeta = ports.wpdb.table_name("usermeta");
    let term: Vec<u8> = if ["login", "nicename", "email", "url", "registered"]
        .iter()
        .any(|n| is_str(orderby, n))
    {
        [b"user_".as_slice(), &to_php_string(orderby)].concat()
    } else if [
        "user_login",
        "user_nicename",
        "user_email",
        "user_url",
        "user_registered",
    ]
    .iter()
    .any(|n| is_str(orderby, n))
    {
        to_php_string(orderby)
    } else if is_str(orderby, "name") || is_str(orderby, "display_name") {
        b"display_name".to_vec()
    } else if is_str(orderby, "post_count") {
        let posts = ports.wpdb.table_name("posts");
        let where_ = ports.posts.posts_by_author_sql(
            &PhpValue::Str(b"post".to_vec()),
            true,
            &PhpValue::Null,
            &PhpValue::Bool(false),
        )?;
        let join = [
            b" LEFT OUTER JOIN (\n\t\t\t\tSELECT post_author, COUNT(*) as post_count\n\t\t\t\tFROM ".as_slice(),
            posts.as_bytes(),
            b"\n\t\t\t\t",
            &where_,
            b"\n\t\t\t\tGROUP BY post_author\n\t\t\t) p ON (",
            users.as_bytes(),
            b".ID = p.post_author)",
        ]
        .concat();
        state.query_from = PhpValue::Str([to_php_string(&state.query_from), join].concat());
        b"post_count".to_vec()
    } else if is_str(orderby, "ID") || is_str(orderby, "id") {
        b"ID".to_vec()
    } else if is_str(orderby, "meta_value")
        || steps.get(state, &PhpValue::Str(b"meta_key".to_vec()))? == *orderby
    {
        format!("{usermeta}.meta_value").into_bytes()
    } else if is_str(orderby, "meta_value_num") {
        format!("{usermeta}.meta_value+0").into_bytes()
    } else if is_str(orderby, "include") && !is_empty(var(&state.query_vars, "include")) {
        let ids: Vec<String> = parse_id_list(var(&state.query_vars, "include"))
            .iter()
            .map(i64::to_string)
            .collect();
        format!("FIELD( {users}.ID, {} )", ids.join(",")).into_bytes()
    } else if is_str(orderby, "nicename__in") {
        let list = escaped_list(var(&state.query_vars, "nicename__in"), ports)?;
        [b"FIELD( user_nicename, '".as_slice(), &list, b"' )"].concat()
    } else if is_str(orderby, "login__in") {
        let list = escaped_list(var(&state.query_vars, "login__in"), ports)?;
        [b"FIELD( user_login, '".as_slice(), &list, b"' )"].concat()
    } else if let Some(clause) =
        entry(&clauses, &key_of(orderby)).filter(|c| !matches!(c, PhpValue::Null))
    {
        let alias = ports.sql.esc_sql(var(clause, "alias"))?;
        let cast = ports.sql.esc_sql(var(clause, "cast"))?;
        [
            b"CAST(".as_slice(),
            &to_php_string(&alias),
            b".meta_value AS ",
            &to_php_string(&cast),
            b")",
        ]
        .concat()
    } else {
        Vec::new()
    };
    Ok(PhpValue::Str(term))
}

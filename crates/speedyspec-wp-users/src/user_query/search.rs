//! The user search (class-wp-user-query.php L688-L736 and L941-L958).

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_db_contracts::WpValue;
use speedyspec_wp_users_contracts::UserError;

use super::UserQueryPorts;
use super::vars::{esc_like, trim_bytes};
use crate::php::{hs, numeric_string};

/// The search term with its wildcards taken off, and which ends had one (L698-L711): `both`, `leading`,
/// `trailing`, or none.
pub fn search_wild(search: &[u8]) -> (Vec<u8>, Option<&'static str>) {
    let leading = search.first() == Some(&b'*');
    let trailing = search.last() == Some(&b'*');
    let wild = match (leading, trailing) {
        (true, true) => Some("both"),
        (true, false) => Some("leading"),
        (false, true) => Some("trailing"),
        (false, false) => None,
    };
    let term = if wild.is_some() {
        trim_bytes(search, b"*").to_vec()
    } else {
        search.to_vec()
    };
    (term, wild)
}

/// The columns searched when the query names none (L717-L727): the email for an `@`, the login and ID for a
/// number, the URL for `http(s)://` unless on a large multisite network, else five columns.
pub fn default_search_columns(
    search: &[u8],
    large_network: bool,
    multisite: bool,
) -> Vec<&'static str> {
    if search.contains(&b'@') {
        vec!["user_email"]
    } else if numeric_string(search) {
        vec!["user_login", "ID"]
    } else if (search.starts_with(b"http://") || search.starts_with(b"https://"))
        && !(multisite && large_network)
    {
        vec!["user_url"]
    } else {
        vec![
            "user_login",
            "user_url",
            "user_email",
            "user_nicename",
            "display_name",
        ]
    }
}

/// `WP_User_Query::get_search_sql( $search, $columns, $wild )` (L941-L958): `ID` compared with `=`, every other
/// column with `LIKE` and the wildcards, through `$wpdb->prepare()`.
pub fn get_search_sql(
    search: &PhpValue,
    columns: &PhpValue,
    wild: &PhpValue,
    ports: &UserQueryPorts,
) -> Result<Vec<u8>, UserError> {
    let wild = match wild {
        PhpValue::Str(w) => w.as_slice(),
        _ => b"",
    };
    let leading: &[u8] = if wild == b"leading" || wild == b"both" {
        b"%"
    } else {
        b""
    };
    let trailing: &[u8] = if wild == b"trailing" || wild == b"both" {
        b"%"
    } else {
        b""
    };
    let term = speedyspec_php_serialize::semantics::to_php_string(search);
    let like = [leading, &esc_like(&term), trailing].concat();
    let mut searches: Vec<Vec<u8>> = Vec::new();
    if let PhpValue::Array(items) = columns {
        for (_, column) in items {
            let column = speedyspec_php_serialize::semantics::to_php_string(column);
            let (template, arg) = if column == b"ID" {
                ([column.as_slice(), b" = %s"].concat(), hs(&term))
            } else {
                ([column.as_slice(), b" LIKE %s"].concat(), hs(&like))
            };
            searches.push(
                ports
                    .wpdb
                    .prepare(Some(&template), &[arg as WpValue])
                    .unwrap_or_default(),
            );
        }
    }
    Ok([
        b" AND (".as_slice(),
        &searches.join(b" OR ".as_slice()),
        b")",
    ]
    .concat())
}

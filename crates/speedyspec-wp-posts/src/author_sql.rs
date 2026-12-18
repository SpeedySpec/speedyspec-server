//! `get_posts_by_author_sql()` and `get_private_posts_cap_sql()` (post.php, 7.2-RC2 L7897-L7990): the `WHERE`
//! clause that limits a post query to what the current user may read.

use speedyspec_php_serialize::semantics::{is_empty, to_array_key, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{PostError, PostType};

/// What the clause reads (Port): the post type registry, the users functions, the deprecated
/// `pub_priv_sql_capability` filter and `$wpdb->prepare()`.
pub trait AuthorSqlPorts {
    /// `get_post_type_object( $name )`.
    fn post_type(&self, name: &str) -> Option<PostType>;
    /// `apply_filters_deprecated( 'pub_priv_sql_capability', array( '' ), '3.2.0' )`.
    fn deprecated_capability(&self) -> Result<PhpValue, PostError>;
    /// `current_user_can( $capability )`.
    fn current_user_can(&self, capability: &PhpValue) -> Result<bool, PostError>;
    /// `is_user_logged_in()`.
    fn is_user_logged_in(&self) -> Result<bool, PostError>;
    /// `get_current_user_id()`.
    fn get_current_user_id(&self) -> Result<u64, PostError>;
    /// `$wpdb->prepare( ' AND post_author = %d', $post_author )`.
    fn prepare_author(&self, author: &PhpValue) -> Result<Vec<u8>, PostError>;
}

/// `get_posts_by_author_sql( $post_type, $full, $post_author, $public_only )`.
pub fn posts_by_author_sql(
    post_type: &PhpValue,
    full: bool,
    post_author: Option<&PhpValue>,
    public_only: bool,
    ports: &dyn AuthorSqlPorts,
) -> Result<Vec<u8>, PostError> {
    let post_types: Vec<PhpValue> = match post_type {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        other => vec![other.clone()],
    };
    let mut clauses: Vec<Vec<u8>> = Vec::new();
    for post_type in &post_types {
        let Some(object) = type_object(post_type, ports) else {
            continue;
        };
        let mut cap = !is_empty(&ports.deprecated_capability()?);
        if !cap {
            cap = ports.current_user_can(&read_private_posts(&object))?;
        }
        let mut status = b"post_status = 'publish'".to_vec();
        if !public_only {
            if cap {
                status.extend_from_slice(b" OR post_status = 'private'");
            } else if ports.is_user_logged_in()? {
                let id = ports.get_current_user_id()?;
                match post_author {
                    None => own_private(&mut status, id),
                    Some(_) if !full => own_private(&mut status, id),
                    Some(author) if i64::try_from(id).ok() == Some(to_php_int(author)) => {
                        status.extend_from_slice(b" OR post_status = 'private'");
                    }
                    Some(_) => {}
                }
            }
        }
        clauses.push(
            [
                b"( post_type = '".as_slice(),
                &to_php_string(post_type),
                b"' AND ( ",
                &status,
                b" ) )",
            ]
            .concat(),
        );
    }
    if clauses.is_empty() {
        return Ok(if full {
            b"WHERE 1 = 0".to_vec()
        } else {
            b"1 = 0".to_vec()
        });
    }
    let mut sql = [b"( ".as_slice(), &clauses.join(b" OR ".as_slice()), b" )"].concat();
    if let Some(author) = post_author {
        sql.extend(ports.prepare_author(author)?);
    }
    if full {
        sql.splice(0..0, b"WHERE ".iter().copied());
    }
    Ok(sql)
}

/// `" OR post_status = 'private' AND post_author = $id"`: the user's own private posts.
fn own_private(status: &mut Vec<u8>, id: u64) {
    status.extend_from_slice(
        format!(" OR post_status = 'private' AND post_author = {id}").as_bytes(),
    );
}

/// `get_post_type_object( $post_type )`: `null` for a value that is not scalar, as for an unregistered name.
fn type_object(post_type: &PhpValue, ports: &dyn AuthorSqlPorts) -> Option<PostType> {
    if !matches!(
        post_type,
        PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Str(_)
    ) {
        return None;
    }
    let name = match to_array_key(post_type)? {
        PhpKey::Int(n) => n.to_string(),
        PhpKey::Str(s) => String::from_utf8_lossy(&s).into_owned(),
    };
    ports.post_type(&name)
}

/// `$post_type_obj->cap->read_private_posts`, `null` when it is not there.
fn read_private_posts(object: &PostType) -> PhpValue {
    let properties = match object.get("cap") {
        Some(PhpValue::Object { properties, .. }) => properties,
        _ => return PhpValue::Null,
    };
    properties
        .iter()
        .find(|(k, _)| matches!(k, PhpKey::Str(s) if s.as_slice() == b"read_private_posts"))
        .map_or(PhpValue::Null, |(_, v)| v.clone())
}

/// `get_private_posts_cap_sql( $post_type )`: `get_posts_by_author_sql( $post_type, false )`.
pub fn private_posts_cap_sql(
    post_type: &PhpValue,
    ports: &dyn AuthorSqlPorts,
) -> Result<Vec<u8>, PostError> {
    posts_by_author_sql(post_type, false, None, false, ports)
}

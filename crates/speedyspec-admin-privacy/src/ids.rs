//! Which requests a route acts on: the type it acts on (`request_type()`), and the ids it is given kept to requests
//! of that type, all or nothing (`wp_admin_privacy_request_ids()`), before anything changes.

use speedyspec_admin_contracts::{AdminCall, AdminError};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_posts_contracts::{Filter, Post, PostId, PostRef, Posts};
use speedyspec_wp_privacy_contracts::RequestType;

use crate::PrivacyPorts;
use crate::errors::{internal, invalid_request, unavailable};

/// The post type of a request.
const USER_REQUEST: &str = "user_request";

/// `request_type( $request )`: the body's `type`; or, without one, the type of the request the route's `id` names
/// (its `post_name`), read only to choose the capability; `None` for an id that is no request.
///
/// A post that cannot be read is 500 (`internal`), as [`request_ids`] answers it; the caller still answers 401 first
/// for a signed-out caller.
pub(crate) fn request_type(
    p: &PrivacyPorts,
    call: &AdminCall,
) -> Result<Option<RequestType>, AdminError> {
    if let Some(Value::String(kind)) = crate::param(call, "type")
        && !kind.is_empty()
    {
        return Ok(RequestType::parse(kind));
    }
    let id = crate::route_id(call);
    if id <= 0 {
        return Ok(None);
    }
    let Some(post) = posts(p)?
        .get(PostRef::Id(PostId(id as u64)), Filter::Raw)
        .map_err(|_| internal(p))?
    else {
        return Ok(None);
    };
    if post.post_type.as_str() != USER_REQUEST {
        return Ok(None);
    }
    Ok(std::str::from_utf8(post.name.as_bytes())
        .ok()
        .and_then(RequestType::parse))
}

/// `wp_admin_privacy_request_ids( $type, $ids )`: the requests `ids` name, unique, in order; refused all or nothing
/// (400 `privacy_request_invalid`) when one is not a positive integer (or a string of digits) naming a
/// `user_request` post whose `post_name` is `kind`. A post that cannot be read is 500; the posts area unbound is 501 `posts`.
pub(crate) fn request_ids(
    p: &PrivacyPorts,
    kind: RequestType,
    ids: &Value,
) -> Result<Vec<u64>, AdminError> {
    let given: Vec<&Value> = match ids {
        Value::List(items) => items.iter().collect(),
        Value::Map(entries) => entries.values().collect(),
        Value::Null => Vec::new(),
        one => vec![one],
    };
    let mut requests: Vec<u64> = Vec::with_capacity(given.len());
    if !given.is_empty() {
        posts(p)?;
    }
    for id in given {
        let id = match id {
            Value::Int(id) if *id > 0 => Some(*id as u64),
            Value::String(digits)
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) =>
            {
                digits.parse::<u64>().ok().filter(|id| *id > 0)
            }
            _ => None,
        };
        let post = match id {
            Some(id) => posts(p)?
                .get(PostRef::Id(PostId(id)), Filter::Raw)
                .map_err(|_| internal(p))?,
            None => None,
        };
        let Some(post) = post.filter(|post| is_request_of(post, kind)) else {
            return Err(invalid_request(p));
        };
        if !requests.contains(&post.id.0) {
            requests.push(post.id.0);
        }
    }
    Ok(requests)
}

/// `get_post()`: 501 `ss_admin_unavailable` with area `posts` when the posts area is unbound.
fn posts(p: &PrivacyPorts) -> Result<&dyn Posts, AdminError> {
    p.posts.as_deref().ok_or_else(|| unavailable("posts"))
}

/// A `user_request` post whose `post_name` is `kind`.
fn is_request_of(post: &Post, kind: RequestType) -> bool {
    post.post_type.as_str() == USER_REQUEST && post.name.as_bytes() == kind.as_str().as_bytes()
}

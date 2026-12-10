//! `GET posts/locks`: who is editing which post of the list, as `WP_REST_Admin_Posts_Controller::get_locks()` answers
//! it from `wp_check_locked_posts()` (the classic list's heartbeat): for each post another user has locked, that the
//! caller may edit, `text` and the avatar URLs at 18 and 36 pixels (null without avatars). The answer is an object
//! keyed by the post id as a string, `{}` when no post is locked; the user's `name` is not sent and
//! `heartbeat_received` does not fire.
//!
//! The order is the reference's: the arguments (the REST server's validation), `check_list`, then the work. An area
//! the work needs that is not bound answers what the reference could not: the locks found so far (none for
//! `post-editing` and `users`, where nothing is called) and `"unavailable"`, as this is a read.
//!
//! Patterns: Transaction Script (`check_locked_posts`, after the reference function).

use speedyspec_admin_content::errors::{checked, internal};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentPorts, ContentPortsFactory, absint_ids, parse_args,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::UserField;

use crate::permissions::check_list;

/// One lock, as `wp_check_locked_posts()` sends it (without the `name` the route drops).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LockInfo {
    pub text: String,
    pub avatar_src: Option<String>,
    pub avatar_src_2x: Option<String>,
}

/// The route's handler.
pub(crate) struct Locks {
    pub(crate) ports: ContentPortsFactory,
}

impl Locks {
    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("ids", ArgType::Array(Some(Box::new(ArgType::Integer)))).required(),
            ArgSpec::new("postType", ArgType::String).required(),
        ]
    }
}

impl PlainRouteHandler for Locks {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &Self::specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let user = call.user;
        check_list(&p, user, args.get("postType").unwrap_or(&Value::Null))?;

        // The areas the work calls, resolved first: an unbound one calls nothing.
        let mut missing = Vec::new();
        if p.post_locks.is_none() {
            missing.push("post-editing");
        }
        if p.users.is_none() {
            missing.push("users");
        }
        if !missing.is_empty() {
            return Ok(answer(Vec::new(), &missing));
        }

        let keys: Vec<String> = absint_ids(args.get("ids").unwrap_or(&Value::Null))
            .into_iter()
            .map(|id| format!("post-{id}"))
            .collect();
        let locks = check_locked_posts(&p, user, &keys)?;
        // Avatars wanted but not bound: the locks carry no sources, and the answer says why.
        let avatars_missing = p.avatars.is_none() && !locks.is_empty() && show_avatars(&p)?;
        let unavailable: &[&str] = if avatars_missing { &["avatars"] } else { &[] };
        Ok(answer(locks, unavailable))
    }
}

/// The answer: the locks keyed by id, then `unavailable` as one more key when something was missing (no id can collide
/// with it).
fn answer(locks: Vec<(String, LockInfo)>, unavailable: &[&str]) -> AdminReply {
    let text = |value: Option<String>| value.map_or(Value::Null, Value::String);
    let mut map = indexmap::IndexMap::new();
    for (id, lock) in locks {
        map.insert(
            id,
            Value::map([
                ("text", Value::String(lock.text)),
                ("avatarSrc", text(lock.avatar_src)),
                ("avatarSrc2x", text(lock.avatar_src_2x)),
            ]),
        );
    }
    if !unavailable.is_empty() {
        map.insert(
            "unavailable".to_owned(),
            Value::List(
                unavailable
                    .iter()
                    .map(|area| Value::String((*area).to_owned()))
                    .collect(),
            ),
        );
    }
    AdminReply::ok(Value::Map(map))
}

/// `wp_check_locked_posts( array(), array( 'wp-check-locked-posts' => $keys ), $screen_id )` as the route uses it:
/// the locks of the posts `keys` (`post-{id}`) name, each keyed by the id as `absint( substr( $key, 5 ) )`, in the order
/// the keys came (a key given twice keeps its first place). A key without an id is skipped; so is a lock held by a
/// user that is gone, and one on a post the caller may not edit. With `post-editing` or `users` unbound nothing is
/// found; with `avatars` unbound the sources are null.
pub(crate) fn check_locked_posts(
    p: &ContentPorts,
    user: Option<u64>,
    keys: &[String],
) -> Result<Vec<(String, LockInfo)>, AdminError> {
    let mut found: Vec<(String, LockInfo)> = Vec::new();
    let (Some(locks), Some(users)) = (&p.post_locks, &p.users) else {
        return Ok(found);
    };
    for key in keys {
        let id: u64 = key
            .get(5..)
            .and_then(|digits| digits.parse::<i64>().ok())
            .map_or(0, i64::unsigned_abs);
        if id == 0 {
            continue;
        }
        let post_id = i64::try_from(id).unwrap_or(i64::MAX);
        let Some(holder) = locks
            .check(post_id)
            .or_else(|_| checked(p, Err(internal(p))))?
        else {
            continue;
        };
        let Some(holder) = users
            .user_by(UserField::Id, holder.to_string().as_bytes())
            .or_else(|_| checked(p, Err(internal(p))))?
        else {
            continue;
        };
        if !p.identity.can(user, "edit_post", &[Value::Int(post_id)]) {
            continue;
        }
        let name = String::from_utf8_lossy(&holder.display_name).into_owned();
        let template = p.helpers.translate("%s is currently editing");
        // A translation is a format a `gettext` filter may supply: PHP's `sprintf()` (a throw is a fatal).
        let text = checked(
            p,
            Ok(p.helpers.sprintf(&template, &[Value::from(name.as_str())])),
        )?;
        let mut lock = LockInfo {
            text,
            avatar_src: None,
            avatar_src_2x: None,
        };
        if let Some(avatars) = &p.avatars
            && show_avatars(p)?
        {
            let email = String::from_utf8_lossy(&holder.email).into_owned();
            lock.avatar_src = Some(avatars.avatar_url(&email, 18, "", false));
            lock.avatar_src_2x = Some(avatars.avatar_url(&email, 36, "", false));
        }
        let id = id.to_string();
        match found.iter_mut().find(|(k, _)| *k == id) {
            Some(slot) => slot.1 = lock,
            None => found.push((id, lock)),
        }
    }
    Ok(found)
}

/// `get_option( 'show_avatars' )`, as PHP reads its truth.
fn show_avatars(p: &ContentPorts) -> Result<bool, AdminError> {
    let value = p
        .options
        .get_option("show_avatars", None)
        .or_else(|_| checked(p, Err(internal(p))))?;
    Ok(truthy(value.read().as_ref()))
}

/// PHP's `(bool)` of an option value.
fn truthy(value: &HookValue) -> bool {
    match value {
        HookValue::Null => false,
        HookValue::Bool(b) => *b,
        HookValue::Int(i) => *i != 0,
        HookValue::Float(f) => *f != 0.0,
        HookValue::Str(s) => {
            let s: &str = s;
            !(s.is_empty() || s == "0")
        }
        _ => true,
    }
}

//! `POST ss-admin-api/v1/users/bulk` (operation `ss-admin-api/users-bulk`; `bulk_items()`): a bulk action of the
//! Users list, as `users.php` runs it, answered as where it sends the browser.
//!
//! Each action is a Strategy ([`BulkAction`]): `promote` gives the users a role ([`change_roles`]),
//! `resetpassword` sends the reset links ([`send_password_resets`]), `delete` and `remove` go to their
//! confirmation, and any other action runs the plugins' handlers of `handle_bulk_actions-users` in the `users`
//! screen (the `BulkActions` port, which captures a handler's redirect and restores the screen). The role change and
//! the resets check every ID before anything changes: one refused ID refuses the batch, with nothing written.
//!
//! An operation: a plugin's action fires `handle_bulk_actions-users`.
//!
//! Also the request arguments the three Users list routes share ([`RouteArgs`]), and the PHP casts their IDs go
//! through ([`absint_ids`], [`IdMap`]).

use std::collections::BTreeMap;

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::{php_int, rest_integer};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::UserId;

use crate::create_user::role_forbidden;
use crate::errors::{
    InvalidParam, checked, invalid_params, missing_params, not_of_type, run_write, unavailable,
    write_failed,
};
use crate::form::{editable_role, role_promotes};
use crate::list_path::{confirmation_path, list_query, redirect_reply, site_path, users_list_path};
use crate::permissions::check_capability;
use crate::save_user::editable_roles;
use crate::{UsersPorts, UsersPortsFactory, is_object, param, user_by_id};

/// The words of the list's refusal (`bulk_permissions_check()`), which the delete and remove routes check first too.
pub(crate) const CANNOT_LIST: &str = "Sorry, you are not allowed to list users.";

/// The words of a refused role change or password reset.
const NOT_EDITABLE: &str = "Sorry, you are not allowed to edit this user.";

/// `delete_users`, 400: deletion is refused on a network, before anything else.
pub(crate) fn delete_refused(p: &UsersPorts) -> AdminError {
    error(
        "delete_users",
        p.helpers
            .translate("User deletion is not allowed from this screen."),
        400,
    )
}

/// `remove_users`, 400: removal is refused on a single site, before anything else.
pub(crate) fn remove_refused(p: &UsersPorts) -> AdminError {
    error(
        "remove_users",
        p.helpers.translate("You cannot remove users."),
        400,
    )
}

// ---- The arguments ----------------------------------------------------------------------------------------------

/// The arguments of the Users list routes as `WP_REST_Request` checks them, before the permission (Notification:
/// every refused argument collected, answered at once in the order the route registers them).
pub(crate) struct RouteArgs<'a> {
    p: &'a UsersPorts,
    call: &'a AdminCall,
    refused: Vec<InvalidParam>,
}

impl<'a> RouteArgs<'a> {
    pub(crate) fn new(p: &'a UsersPorts, call: &'a AdminCall) -> Self {
        RouteArgs {
            p,
            call,
            refused: Vec::new(),
        }
    }

    /// A `string` argument, `''` when not given (null is not given).
    pub(crate) fn text(&mut self, name: &'static str) -> String {
        match param(self.call, name) {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(_) => {
                self.refused.push(not_of_type(self.p, name, "string"));
                String::new()
            }
        }
    }

    /// An `object` argument (`rest_is_object()`), as given; null when not given.
    pub(crate) fn object(&mut self, name: &'static str) -> Value {
        match param(self.call, name) {
            None => Value::Null,
            Some(value) if is_object(value) => value.clone(),
            Some(_) => {
                self.refused.push(not_of_type(self.p, name, "object"));
                Value::Null
            }
        }
    }

    /// The `ids` argument (an array of integers, `[]` by default), sanitized as the schema does (a list given as
    /// text split by `wp_parse_list()`, each entry `(int)`), then [`absint_ids`].
    pub(crate) fn ids(&mut self) -> Vec<u64> {
        let entries: Vec<(String, Value)> = match param(self.call, "ids") {
            None | Some(Value::Null) => return Vec::new(),
            Some(Value::List(items)) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
            Some(Value::Map(entries)) if entries.keys().all(|k| k.parse::<i64>().is_ok()) => {
                entries
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            }
            Some(
                scalar @ (Value::String(_) | Value::Int(_) | Value::Float(_) | Value::Bool(_)),
            ) => wp_parse_list(&php_strval(scalar).unwrap_or_default())
                .into_iter()
                .enumerate()
                .map(|(i, piece)| (i.to_string(), Value::from(piece)))
                .collect(),
            Some(_) => {
                self.refused.push(not_of_type(self.p, "ids", "array"));
                return Vec::new();
            }
        };
        let mut ints = Vec::with_capacity(entries.len());
        for (index, value) in entries {
            match rest_integer(&value) {
                Some(id) => ints.push(Value::Int(id)),
                None => {
                    self.refuse_entry(&index);
                    return Vec::new();
                }
            }
        }
        absint_ids(&Value::List(ints))
    }

    /// `ids[{index}] is not of type integer.`, as `rest_validate_value_from_schema()` refuses an array's entry.
    fn refuse_entry(&mut self, index: &str) {
        let entry = format!("ids[{index}]");
        self.refused.push(InvalidParam {
            name: "ids",
            code: "rest_invalid_type",
            message: self
                .p
                .helpers
                .translate("%1$s is not of type %2$s.")
                .replacen("%1$s", &entry, 1)
                .replacen("%2$s", "integer", 1),
            data: Value::map([("param", Value::from(entry))]),
        });
    }

    /// Every argument read: `Err` the `rest_invalid_param` reply when one was refused.
    pub(crate) fn finish(self) -> Result<(), AdminReply> {
        if self.refused.is_empty() {
            Ok(())
        } else {
            Err(invalid_params(self.p, &self.refused))
        }
    }
}

/// `wp_parse_list( $text )`: split at commas and whitespace, empty pieces dropped.
fn wp_parse_list(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|piece| !piece.is_empty())
        .map(str::to_owned)
        .collect()
}

// ---- The PHP casts of IDs ---------------------------------------------------------------------------------------

/// `absint( $value )`: `abs( (int) $value )`; an array is 1 when it has entries.
pub(crate) fn absint(value: &Value) -> u64 {
    match value {
        Value::List(items) => u64::from(!items.is_empty()),
        Value::Map(entries) => u64::from(!entries.is_empty()),
        other => php_int(other).unsigned_abs(),
    }
}

/// `array_values( array_filter( array_map( 'absint', (array) $ids ) ) )`: each ID made a positive integer, those
/// that are 0 (`0`, a non-numeric string, null) dropped. A scalar is one ID; null is none.
pub fn absint_ids(given: &Value) -> Vec<u64> {
    let entries: Vec<&Value> = match given {
        Value::Null => Vec::new(),
        Value::List(items) => items.iter().collect(),
        Value::Map(entries) => entries.values().collect(),
        scalar => vec![scalar],
    };
    entries
        .into_iter()
        .map(absint)
        .filter(|id| *id > 0)
        .collect()
}

/// PHP's `(string)` of a scalar (`is_scalar()`): a boolean `'1'` or `''`; `None` for anything else.
pub(crate) fn php_strval(value: &Value) -> Option<String> {
    match value {
        Value::Bool(b) => Some(if *b { "1" } else { "" }.to_owned()),
        Value::Int(n) => Some(n.to_string()),
        Value::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 => {
            Some(format!("{}", *f as i64))
        }
        Value::Float(f) => Some(f.to_string()),
        Value::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// Users' IDs mapped to a value, as a form posts `delete_option[{id}]` and `reassign_user[{id}]` (the controller's
/// `id_map()`): each positive ID (`absint()` of the key) with a scalar value, cast.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IdMap<T>(pub BTreeMap<u64, T>);

impl<T> IdMap<T> {
    /// `id_map( $given, $cast )`: other keys and values are left out; anything but an object (or array) is empty.
    pub fn read(given: &Value, cast: impl Fn(&Value) -> T) -> Self {
        let entries: Vec<(String, &Value)> = match given {
            Value::Map(entries) => entries.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::List(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => Vec::new(),
        };
        let mut map = BTreeMap::new();
        for (key, value) in entries {
            let id = absint(&Value::from(key));
            if id > 0 && php_strval(value).is_some() {
                map.insert(id, cast(value));
            }
        }
        IdMap(map)
    }

    /// `$map[ $id ]`.
    pub fn get(&self, id: u64) -> Option<&T> {
        self.0.get(&id)
    }

    /// `array() === $map`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// `strval( $value )` of a scalar, the cast of `options`.
pub(crate) fn strval(value: &Value) -> String {
    php_strval(value).unwrap_or_default()
}

/// An ID as the ports take it (`intval()`).
pub(crate) fn id_int(id: u64) -> i64 {
    i64::try_from(id).unwrap_or(i64::MAX)
}

/// The caller as `current_user_can()` asks for them: signed out is `None`.
pub(crate) fn caller(user: UserId) -> Option<u64> {
    u64::try_from(user.0).ok().filter(|u| *u > 0)
}

/// `get_current_user_id()` of a call: 0 signed out.
pub(crate) fn current_user(call: &AdminCall) -> UserId {
    UserId(call.user.and_then(|u| i64::try_from(u).ok()).unwrap_or(0))
}

// ---- The route --------------------------------------------------------------------------------------------------

/// The handler of `ss-admin-api/users-bulk`.
pub(crate) struct UsersBulk {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for UsersBulk {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let request = match BulkRequest::read(&p, call) {
            Ok(request) => request,
            Err(refused) => return Ok(refused),
        };
        let answer = bulk(&p, &request);
        checked(&p, answer)
    }
}

/// What a bulk action is asked with.
struct BulkRequest {
    /// The caller (`get_current_user_id()`).
    user: UserId,
    action: String,
    ids: Vec<u64>,
    role: String,
    /// The list's query, without the transient arguments.
    list: Vec<(String, String)>,
}

impl BulkRequest {
    /// The arguments as `WP_REST_Request` checks them, before the permission: `action` required (a missing one is
    /// answered alone, as `has_valid_params()` answers it before the types), then `action` and `role` strings, `ids`
    /// an array of integers, `list` an object.
    fn read(p: &UsersPorts, call: &AdminCall) -> Result<BulkRequest, AdminReply> {
        if matches!(param(call, "action"), None | Some(Value::Null)) {
            return Err(missing_params(p, &["action"]));
        }
        let mut args = RouteArgs::new(p, call);
        let action = args.text("action");
        let ids = args.ids();
        let role = args.text("role");
        let list = args.object("list");
        args.finish()?;
        Ok(BulkRequest {
            user: current_user(call),
            action,
            ids,
            role,
            list: list_query(Some(&list)),
        })
    }
}

/// `bulk_permissions_check()` (`list_users`), then `bulk_items()`: the list's URL, the list again for no action
/// (`wp_admin_is_bulk_action()`: empty or `-1`) or no IDs, else the action's [`BulkAction`].
fn bulk(p: &UsersPorts, request: &BulkRequest) -> Result<AdminReply, AdminError> {
    check_capability(p, caller(request.user), "list_users", CANNOT_LIST)?;
    let path = p.helpers.admin_url_to(&users_list_path(&request.list));
    let is_bulk_action = !request.action.is_empty() && request.action != "-1";
    if !is_bulk_action || request.ids.is_empty() {
        return Ok(redirect_reply(p, &path, &path));
    }
    strategy(&request.action).run(p, request, &path)
}

/// One bulk action of the Users list (Strategy): runs it and answers where it sends the browser. `path` is the
/// list's URL.
trait BulkAction {
    fn run(
        &self,
        p: &UsersPorts,
        request: &BulkRequest,
        path: &str,
    ) -> Result<AdminReply, AdminError>;
}

/// The strategy of `action`.
fn strategy(action: &str) -> &'static dyn BulkAction {
    match action {
        "promote" => &Promote,
        "resetpassword" => &ResetPasswords,
        "delete" | "remove" => &Confirmation,
        _ => &PluginHandlers,
    }
}

/// `promote`: [`change_roles`] inside the write scope, then the list with `update`.
struct Promote;

impl BulkAction for Promote {
    fn run(
        &self,
        p: &UsersPorts,
        request: &BulkRequest,
        path: &str,
    ) -> Result<AdminReply, AdminError> {
        let unbound = if p.users.is_none() || p.writes.is_none() || p.role_writes.is_none() {
            Some("users")
        } else if p.multisite && p.membership.is_none() {
            Some("membership")
        } else {
            None
        };
        if let Some(area) = unbound {
            // The checks that need only the caller's capabilities answer first: an unbound area never hides a 403.
            let caller = caller(request.user);
            let none = request.role == "none";
            if let Some(refused) = promote_users_refusal(p, caller) {
                return Err(refused);
            }
            for id in request.ids.iter().map(|id| id_int(*id)) {
                if let Some(refused) = promote_user_refusal(p, caller, request.user, id, none) {
                    return Err(refused);
                }
            }
            return Err(unavailable(area));
        }
        let mut update = String::new();
        run_write(p, &mut || {
            update = change_roles(p, request.user, &request.ids, &request.role)?;
            Ok(Value::Bool(true))
        })?;
        let url = p.helpers.add_query_arg("update", &update, path);
        Ok(redirect_reply(p, &url, path))
    }
}

/// `resetpassword`: [`send_password_resets`] inside the write scope, then the list with `reset_count` and `update`.
struct ResetPasswords;

impl BulkAction for ResetPasswords {
    fn run(
        &self,
        p: &UsersPorts,
        request: &BulkRequest,
        path: &str,
    ) -> Result<AdminReply, AdminError> {
        let unbound = if p.reset.is_none() {
            Some("password-reset")
        } else if p.users.is_none() {
            Some("users")
        } else {
            None
        };
        if let Some(area) = unbound {
            // Every ID's `edit_user` answers first: an unbound area never hides a 403.
            if let Some(refused) = edit_users_refusal(p, caller(request.user), &request.ids) {
                return Err(refused);
            }
            return Err(unavailable(area));
        }
        let mut count = 0;
        run_write(p, &mut || {
            count = send_password_resets(p, request.user, &request.ids)?;
            Ok(Value::Bool(true))
        })?;
        let url = p
            .helpers
            .add_query_arg("reset_count", &count.to_string(), path);
        let url = p.helpers.add_query_arg("update", "resetpassword", &url);
        Ok(redirect_reply(p, &url, path))
    }
}

/// `delete` and `remove` (the controller's `confirmation()`): their confirmation screen, with the list as
/// `wp_http_referer` (a path of the site, as classic's request URI); Delete on a network and Remove on a single site
/// are refused (400).
struct Confirmation;

impl BulkAction for Confirmation {
    fn run(
        &self,
        p: &UsersPorts,
        request: &BulkRequest,
        path: &str,
    ) -> Result<AdminReply, AdminError> {
        let action = request.action.as_str();
        if action == "delete" && p.multisite {
            return Err(delete_refused(p));
        }
        if action == "remove" && !p.multisite {
            return Err(remove_refused(p));
        }
        let url = p.helpers.admin_url_to(&format!(
            "{}&wp_http_referer={}",
            confirmation_path(action, &request.ids),
            speedyspec_admin::text::rawurlencode(&site_path(path)),
        ));
        Ok(redirect_reply(p, &url, path))
    }
}

/// Any other action: the plugins' handlers of `handle_bulk_actions-users` in the `users` screen, inside the write
/// scope, given the list's URL, the action and the IDs (integers). A handler's captured redirect is followed; else a
/// non-empty string they returned; else the list.
struct PluginHandlers;

impl BulkAction for PluginHandlers {
    fn run(
        &self,
        p: &UsersPorts,
        request: &BulkRequest,
        path: &str,
    ) -> Result<AdminReply, AdminError> {
        let query: BTreeMap<String, String> = request.list.iter().cloned().collect();
        let args = [
            Value::from(path),
            Value::from(request.action.as_str()),
            Value::List(
                request
                    .ids
                    .iter()
                    .map(|id| Value::Int(id_int(*id)))
                    .collect(),
            ),
        ];
        let mut done = None;
        run_write(p, &mut || {
            done = Some(p.bulk.run("users", &query, &args)?);
            Ok(Value::Bool(true))
        })?;
        let Some(done) = done else {
            return Err(write_failed(p));
        };
        if let Some(redirect) = done.redirect {
            return Ok(redirect_reply(p, &redirect, path));
        }
        let url = match &done.result {
            Value::String(url) if !url.is_empty() => url.as_str(),
            _ => path,
        };
        Ok(redirect_reply(p, url, path))
    }
}

// ---- The shared functions ---------------------------------------------------------------------------------------

/// `wp_admin_change_roles( $ids, $role )`: `promote`, or `err_admin_role` when the caller's own role (kept: it is
/// never changed in bulk) would lack `promote_users`.
///
/// Every ID is checked before any role changes: without `promote_users` (`promote_users`), a role outside
/// `get_editable_roles()` (`role_forbidden`; `none` is no role on this site), an ID without `promote_user`
/// (`promote_user`), one's own role removed (`own_role`) or, on a network, a user who is not a member of the site
/// (`not_member`) refuses the whole batch (403) and changes nothing.
pub(crate) fn change_roles(
    p: &UsersPorts,
    user: UserId,
    ids: &[u64],
    role: &str,
) -> Result<String, AdminError> {
    let caller = caller(user);
    if let Some(refused) = promote_users_refusal(p, caller) {
        return Err(refused);
    }
    let (Some(writes), Some(role_writes)) = (&p.writes, &p.role_writes) else {
        return Err(unavailable("users"));
    };

    let roles = editable_roles(p, writes.as_ref())?;
    let none = role == "none";
    let entry = if none {
        None
    } else {
        editable_role(&roles, role)
    };
    if role.is_empty() || role == "0" || (!none && entry.is_none()) {
        return Err(role_forbidden(p));
    }

    let mut update = "promote";
    let mut changing = Vec::new();
    for id in ids.iter().map(|id| id_int(*id)) {
        if let Some(refused) = promote_user_refusal(p, caller, user, id, none) {
            return Err(refused);
        }
        if id == user.0 {
            if !role_promotes(entry)
                && !(p.multisite && p.identity.can(caller, "manage_network_users", &[]))
            {
                update = "err_admin_role";
            }
            continue;
        }
        if p.multisite {
            let Some(membership) = &p.membership else {
                return Err(unavailable("membership"));
            };
            if !membership
                .is_member(UserId(id), p.current_blog)
                .map_err(|_| write_failed(p))?
            {
                return Err(error(
                    "not_member",
                    p.helpers
                        .translate("One of the selected users is not a member of this site."),
                    403,
                ));
            }
        }
        changing.push(id);
    }

    let new_role = if none { "" } else { role };
    for id in changing {
        if user_by_id(p, id)?.is_some() {
            role_writes
                .set_role(UserId(id), new_role)
                .map_err(|_| write_failed(p))?;
        }
    }
    Ok(update.to_owned())
}

/// `wp_admin_send_password_resets( $ids )`: how many links were sent. Every ID is checked for `edit_user` (403
/// `edit_user`) before any link is sent; the caller is skipped; a link `retrieve_password()` could not send is not
/// counted.
pub(crate) fn send_password_resets(
    p: &UsersPorts,
    user: UserId,
    ids: &[u64],
) -> Result<u64, AdminError> {
    let Some(reset) = &p.reset else {
        return Err(unavailable("password-reset"));
    };
    if let Some(refused) = edit_users_refusal(p, caller(user), ids) {
        return Err(refused);
    }
    let ids: Vec<i64> = ids.iter().map(|id| id_int(*id)).collect();
    let mut count = 0;
    for id in ids {
        if id == user.0 {
            continue;
        }
        let Some(found) = user_by_id(p, id)? else {
            continue;
        };
        let login = String::from_utf8_lossy(&found.login).into_owned();
        if reset
            .retrieve_password(&login)
            .map_err(|_| write_failed(p))?
            .is_ok()
        {
            count += 1;
        }
    }
    Ok(count)
}

/// `wp_admin_change_roles()`'s first check: without `promote_users`, 403 `promote_users`.
fn promote_users_refusal(p: &UsersPorts, caller: Option<u64>) -> Option<AdminError> {
    (!p.identity.can(caller, "promote_users", &[]))
        .then(|| error("promote_users", p.helpers.translate(NOT_EDITABLE), 403))
}

/// `wp_admin_change_roles()`'s check of one ID that needs only the caller: without `promote_user`, 403
/// `promote_user`; the caller's own role removed (`none`), 403 `own_role`.
fn promote_user_refusal(
    p: &UsersPorts,
    caller: Option<u64>,
    user: UserId,
    id: i64,
    none: bool,
) -> Option<AdminError> {
    if !p.identity.can(caller, "promote_user", &[Value::Int(id)]) {
        return Some(error(
            "promote_user",
            p.helpers.translate(NOT_EDITABLE),
            403,
        ));
    }
    (id == user.0 && none).then(|| {
        error(
            "own_role",
            p.helpers
                .translate("Sorry, you cannot remove your own role."),
            403,
        )
    })
}

/// `wp_admin_send_password_resets()`'s first pass: an ID without `edit_user`, 403 `edit_user`.
fn edit_users_refusal(p: &UsersPorts, caller: Option<u64>, ids: &[u64]) -> Option<AdminError> {
    ids.iter()
        .any(|id| {
            !p.identity
                .can(caller, "edit_user", &[Value::Int(id_int(*id))])
        })
        .then(|| error("edit_user", p.helpers.translate(NOT_EDITABLE), 403))
}

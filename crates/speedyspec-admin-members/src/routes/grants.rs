//! `members/{member}/grants` and `members/{member}/grants/{user}`.

use speedyspec_admin_contracts::{AdminCall, AdminReply};
use speedyspec_admin_members_contracts::Grant;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::UserLookup;

use super::{
    MembersStore, Out, error, int, invalid_param, member_id, member_not_found, unavailable, user_id,
};

/// `{user, member, role, localLogin, readOnly, revision}`.
fn view(grant: &Grant) -> Value {
    Value::map([
        ("user", int(grant.user)),
        ("member", int(grant.member.get())),
        ("role", grant.role.clone().map_or(Value::Null, Value::from)),
        (
            "localLogin",
            grant.local_login.clone().map_or(Value::Null, Value::from),
        ),
        ("readOnly", Value::Bool(grant.read_only)),
        ("revision", int(grant.revision)),
    ])
}

/// `GET members/{member}/grants`.
pub(super) fn list(ports: &MembersStore, call: &AdminCall) -> Out<AdminReply> {
    let member = member_id(call)?;
    ports.registry.get(member)?.ok_or_else(member_not_found)?;
    let grants = ports.grants.for_member(member)?;
    Ok(AdminReply::ok(Value::List(
        grants.iter().map(view).collect(),
    )))
}

/// `PUT members/{member}/grants/{user}`: an absent field keeps its value, `null` clears it.
pub(super) fn put(
    ports: &MembersStore,
    users: Option<&dyn UserLookup>,
    call: &AdminCall,
) -> Out<AdminReply> {
    let member = member_id(call)?;
    let user = user_id(call)?;
    ports.registry.get(member)?.ok_or_else(member_not_found)?;
    let Some(users) = users else {
        return Err(unavailable("users"));
    };
    let exists = users
        .user_login(&PhpValue::Int(i64::try_from(user).unwrap_or(i64::MAX)))
        .map_err(|_| {
            error(
                "ss_admin_members_failed",
                "The connected sites could not be changed.",
                500,
            )
        })?
        .is_some();
    if !exists {
        return Err(error(
            "ss_admin_invalid_user",
            "No such user on this hub.",
            400,
        ));
    }

    let mut grant = ports.grants.get(user, member)?.unwrap_or(Grant {
        user,
        member,
        role: None,
        local_login: None,
        read_only: false,
        revision: 0,
    });
    let body = &call.body;
    if let Some(value) = body.get("role") {
        grant.role = nullable_string(value, "role")?;
    }
    if let Some(value) = body.get("localLogin") {
        grant.local_login = nullable_string(value, "localLogin")?;
    }
    match body.get("readOnly") {
        None => {}
        Some(Value::Bool(flag)) => grant.read_only = *flag,
        Some(_) => return Err(invalid_param("readOnly", "a boolean is required")),
    }
    Ok(AdminReply::ok(view(&ports.grants.put(&grant)?)))
}

/// `DELETE members/{member}/grants/{user}`: `{deleted: true, previous}`.
pub(super) fn delete(ports: &MembersStore, call: &AdminCall) -> Out<AdminReply> {
    let member = member_id(call)?;
    let user = user_id(call)?;
    let not_found = || error("ss_admin_grant_not_found", "No such grant.", 404);
    let previous = ports.grants.get(user, member)?.ok_or_else(not_found)?;
    if !ports.grants.remove(user, member)? {
        return Err(not_found());
    }
    Ok(AdminReply::ok(Value::map([
        ("deleted", Value::Bool(true)),
        ("previous", view(&previous)),
    ])))
}

/// `null` is `None`; a string is itself, and must not be empty.
fn nullable_string(value: &Value, key: &str) -> Out<Option<String>> {
    match value {
        Value::Null => Ok(None),
        Value::String(s) if !s.is_empty() => Ok(Some(s.clone())),
        _ => Err(invalid_param(key, "a non-empty string or null is required")),
    }
}

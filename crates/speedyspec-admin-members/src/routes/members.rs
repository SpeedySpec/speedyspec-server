//! `members` and `members/{member}`.

use speedyspec_admin_contracts::{AdminCall, AdminReply};
use speedyspec_admin_members_contracts::{
    Access, Connection, DatabaseConnection, InstallationId, Member, MembersError, NetworkFacts,
    NewMember, SecretRef, TokenConnection,
};
use speedyspec_operation_contracts::Value;

use super::{
    MembersStore, Out, Stop, error, int, invalid_param, member_id, member_not_found,
    optional_string, positive_field, string_field,
};

/// The secret a member's connection needs.
fn secret_ref(installation: &InstallationId, connection: &Connection) -> SecretRef {
    match connection {
        Connection::Database(_) => SecretRef::db_password(installation),
        Connection::Token(_) => SecretRef::token(installation),
    }
}

/// Whether the member's secret is set. The revealed value is dropped at once and never leaves this function.
fn secret_set(ports: &MembersStore, member: &Member) -> Out<bool> {
    let revealed = ports
        .secrets
        .reveal(&secret_ref(&member.installation, &member.connection))?;
    Ok(revealed.is_some())
}

fn network_view(network: &NetworkFacts) -> Value {
    Value::map([
        ("subdomainInstall", Value::Bool(network.subdomain_install)),
        ("domain", Value::from(network.domain.clone())),
        ("path", Value::from(network.path.clone())),
        ("siteId", int(network.site_id)),
        ("blogId", int(network.blog_id)),
    ])
}

/// The `MemberView`: never the secret.
fn view(ports: &MembersStore, member: &Member) -> Out<Value> {
    let (kind, access, connection) = match &member.connection {
        Connection::Database(db) => (
            if member.network.is_some() {
                "network"
            } else {
                "installation"
            },
            match db.access {
                Access::ReadWrite => "read-write",
                Access::ReadOnly => "read-only",
            },
            Value::map([
                ("host", Value::from(db.host.clone())),
                ("database", Value::from(db.database.clone())),
                ("user", Value::from(db.user.clone())),
                ("tablePrefix", Value::from(db.table_prefix.clone())),
            ]),
        ),
        Connection::Token(token) => (
            "token",
            "token",
            Value::map([
                ("adminApi", Value::from(token.admin_api.clone())),
                ("restRoot", Value::from(token.rest_root.clone())),
            ]),
        ),
    };
    let mut view = Value::map([
        ("id", int(member.id.get())),
        ("installation", Value::from(member.installation.as_str())),
        ("name", Value::from(member.name.clone())),
        ("home", Value::from(member.home.clone())),
        ("siteUrl", Value::from(member.site_url.clone())),
        ("kind", Value::from(kind)),
        ("access", Value::from(access)),
    ]);
    if let (Value::Map(map), Some(network)) = (&mut view, &member.network) {
        map.insert("network".into(), network_view(network));
    }
    if let Value::Map(map) = &mut view {
        map.insert("connection".into(), connection);
        map.insert("secretSet".into(), Value::Bool(secret_set(ports, member)?));
        map.insert("revision".into(), int(member.revision));
    }
    Ok(view)
}

/// `https://host[:port]` with nothing else (a lone trailing `/` is dropped): the origin of a member's admin API.
fn origin(value: &str) -> Option<String> {
    let rest = value.strip_prefix("https://")?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.contains(['/', '?', '#', '@', '\\'])
        || rest.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (host, port, bracketed) = match rest.strip_prefix('[') {
        Some(inner) => {
            let (ip, after) = inner.split_once(']')?;
            let port = match after {
                "" => None,
                _ => Some(after.strip_prefix(':')?),
            };
            (ip, port, true)
        }
        None => match rest.split_once(':') {
            Some((host, port)) => (host, Some(port), false),
            None => (rest, None, false),
        },
    };
    let host_ok = if bracketed {
        !host.is_empty()
            && host
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
    } else {
        !host.is_empty()
            && !host.starts_with(['.', '-'])
            && !host.ends_with(['.', '-'])
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    };
    let port_ok = port.is_none_or(|p| {
        p.len() <= 5
            && p.chars().all(|c| c.is_ascii_digit())
            && p.parse::<u16>().is_ok_and(|n| n > 0)
    });
    (host_ok && port_ok).then(|| rest.to_owned())
}

/// A REST root: a path that starts and ends with `/`.
fn rest_root(value: &str) -> bool {
    value.starts_with('/')
        && value.ends_with('/')
        && !value.contains(['?', '#', '\\'])
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn installation(body: &Value) -> Out<InstallationId> {
    let text = string_field(body, "installation")?;
    InstallationId::parse(&text)
        .map_err(|_| invalid_param("installation", "a lowercase UUID is required"))
}

fn access(value: &str) -> Option<Access> {
    match value {
        "read-write" => Some(Access::ReadWrite),
        "read-only" => Some(Access::ReadOnly),
        _ => None,
    }
}

/// The top-level `access` of a database member, when sent.
fn access_field(body: &Value) -> Out<Option<Access>> {
    match optional_string(body, "access")? {
        None => Ok(None),
        Some(text) => access(&text)
            .map(Some)
            .ok_or_else(|| invalid_param("access", "read-write or read-only")),
    }
}

/// `connection`: `{host, database, user, tablePrefix, charset?, collate?}` or `{adminApi, restRoot}`.
fn connection(body: &Value, default_access: Access) -> Out<Connection> {
    let Some(c @ Value::Map(_)) = body.get("connection") else {
        return Err(invalid_param("connection", "an object is required"));
    };
    if c.get("adminApi").is_some() {
        if let Some(text) = optional_string(body, "access")?
            && text != "token"
        {
            return Err(invalid_param("access", "a token member's access is token"));
        }
        let admin_api = origin(&string_field(c, "adminApi")?).ok_or_else(|| {
            invalid_param("adminApi", "an https origin without a path is required")
        })?;
        let root = string_field(c, "restRoot")?;
        if !rest_root(&root) {
            return Err(invalid_param(
                "restRoot",
                "a path that starts and ends with / is required",
            ));
        }
        return Ok(Connection::Token(TokenConnection {
            admin_api,
            rest_root: root,
        }));
    }
    let prefix = string_field(c, "tablePrefix")?;
    if !prefix
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return Err(invalid_param(
            "tablePrefix",
            "letters, digits and underscores only",
        ));
    }
    Ok(Connection::Database(DatabaseConnection {
        host: string_field(c, "host")?,
        database: string_field(c, "database")?,
        user: string_field(c, "user")?,
        table_prefix: prefix,
        charset: optional_string(c, "charset")?,
        collate: optional_string(c, "collate")?,
        access: access_field(body)?.unwrap_or(default_access),
    }))
}

/// `network`: `{subdomainInstall, domain, path, siteId, blogId}` or `null`.
fn network(value: &Value) -> Out<Option<NetworkFacts>> {
    if matches!(value, Value::Null) {
        return Ok(None);
    }
    let Some(Value::Bool(subdomain_install)) = value.get("subdomainInstall") else {
        return Err(invalid_param("network", "subdomainInstall is a boolean"));
    };
    Ok(Some(NetworkFacts {
        subdomain_install: *subdomain_install,
        domain: string_field(value, "domain")?,
        path: string_field(value, "path")?,
        site_id: positive_field(value.get("siteId"), "siteId")?,
        blog_id: positive_field(value.get("blogId"), "blogId")?,
    }))
}

/// `secret`: a non-empty string.
fn secret(body: &Value) -> Out<Vec<u8>> {
    string_field(body, "secret").map(String::into_bytes)
}

fn failed() -> Stop {
    error(
        "ss_admin_members_failed",
        "The connected sites could not be changed.",
        500,
    )
}

fn stored(ports: &MembersStore, id: speedyspec_admin_members_contracts::MemberId) -> Out<Member> {
    ports.registry.get(id)?.ok_or_else(member_not_found)
}

/// `GET members`.
pub(super) fn list(ports: &MembersStore) -> Out<AdminReply> {
    let members = ports.registry.list()?;
    let views = members
        .iter()
        .map(|m| view(ports, m))
        .collect::<Out<Vec<_>>>()?;
    Ok(AdminReply::ok(Value::List(views)))
}

/// `GET members/{member}`.
pub(super) fn show(ports: &MembersStore, call: &AdminCall) -> Out<AdminReply> {
    let member = stored(ports, member_id(call)?)?;
    Ok(AdminReply::ok(view(ports, &member)?))
}

/// `POST members`: the row, then its secret; a failed secret write removes the row.
pub(super) fn create(ports: &MembersStore, call: &AdminCall, actor: u64) -> Out<AdminReply> {
    let body = &call.body;
    let new = NewMember {
        installation: installation(body)?,
        name: string_field(body, "name")?,
        home: string_field(body, "home")?,
        site_url: string_field(body, "siteUrl")?,
        network: match body.get("network") {
            None => None,
            Some(value) => network(value)?,
        },
        connection: connection(body, Access::ReadWrite)?,
    };
    let secret_value = secret(body)?;
    let id = ports.registry.add(&new)?;
    let name = secret_ref(&new.installation, &new.connection);
    if let Err(e) = ports.secrets.put(&name, &secret_value, actor) {
        // The row without its secret is unusable: undo it, and answer the secret's failure. The undo's own
        // result is ignored on purpose: the client must see the secret's error, and a row that stays is
        // visible as `secretSet: false` and can be deleted.
        let _ = ports.registry.remove(id);
        return Err(e.into());
    }
    let member = stored(ports, id)?;
    let mut reply = AdminReply::ok(view(ports, &member)?);
    reply.status = 201;
    Ok(reply)
}

/// `PUT members/{member}`: the sent fields replace the stored ones; `revision` is the one the client read.
pub(super) fn update(ports: &MembersStore, call: &AdminCall, actor: u64) -> Out<AdminReply> {
    let body = &call.body;
    let current = stored(ports, member_id(call)?)?;
    let revision = positive_field(body.get("revision"), "revision")?;
    let new_secret = match body.get("secret") {
        None => None,
        Some(_) => Some(secret(body)?),
    };

    let mut next = current.clone();
    next.revision = revision;
    if body.get("installation").is_some() && installation(body)? != current.installation {
        return Err(invalid_param(
            "installation",
            "a member's installation cannot change",
        ));
    }
    if let Some(name) = optional_string(body, "name")? {
        next.name = name;
    }
    if let Some(home) = optional_string(body, "home")? {
        next.home = home;
    }
    if let Some(site_url) = optional_string(body, "siteUrl")? {
        next.site_url = site_url;
    }
    if let Some(value) = body.get("network") {
        next.network = network(value)?;
    }
    let default_access = match &current.connection {
        Connection::Database(db) => db.access,
        Connection::Token(_) => Access::ReadWrite,
    };
    if body.get("connection").is_some() {
        let replaced = connection(body, default_access)?;
        if std::mem::discriminant(&replaced) != std::mem::discriminant(&current.connection) {
            return Err(invalid_param(
                "connection",
                "a member's connection kind cannot change",
            ));
        }
        next.connection = replaced;
    } else {
        match &mut next.connection {
            Connection::Database(db) => {
                if let Some(access) = access_field(body)? {
                    db.access = access;
                }
            }
            Connection::Token(_) if body.get("access").is_some() => {
                return Err(invalid_param(
                    "access",
                    "a token member has no access to set",
                ));
            }
            Connection::Token(_) => {}
        }
    }

    let saved = ports.registry.update(&next)?;
    if let Some(value) = new_secret {
        ports
            .secrets
            .put(
                &secret_ref(&saved.installation, &saved.connection),
                &value,
                actor,
            )
            .map_err(|_| failed())?;
    }
    Ok(AdminReply::ok(view(ports, &saved)?))
}

/// `DELETE members/{member}`: the member, its grants, links and secrets; `{deleted: true, previous}`.
pub(super) fn delete(ports: &MembersStore, call: &AdminCall, actor: u64) -> Out<AdminReply> {
    let id = member_id(call)?;
    let member = stored(ports, id)?;
    let previous = view(ports, &member)?;
    // Dependents first and the row last: a failed delete leaves the member in place and can be retried.
    for name in [
        SecretRef::db_password(&member.installation),
        SecretRef::token(&member.installation),
    ] {
        match ports.secrets.delete(&name, actor) {
            Ok(_) | Err(MembersError::NotFound) => {}
            Err(e) => return Err(e.into()),
        }
    }
    for grant in ports.grants.for_member(id)? {
        ports.grants.remove(grant.user, id)?;
    }
    ports.links.remove_member(id)?;
    if !ports.registry.remove(id)? {
        return Err(member_not_found());
    }
    Ok(AdminReply::ok(Value::map([
        ("deleted", Value::Bool(true)),
        ("previous", previous),
    ])))
}

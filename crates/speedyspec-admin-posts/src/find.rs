//! `GET posts/find`: the Find Posts dialog's rows, as `WP_REST_Admin_Posts_Controller::find_items()` answers them from
//! `wp_admin_find_posts()`: the latest posts of every public type but `attachment`, in any status, matching the search
//! when there is one. Raw text, to be shown escaped.
//!
//! The order is the reference's: the arguments, the permission check (`upload_files`: 401, 403), then the query. With
//! `post_query` unbound nothing is called and the answer is no rows with `"unavailable": ["posts"]`, as this is a read.
//!
//! Patterns: Transaction Script (`find_posts`, after the reference function).

use speedyspec_admin_content::errors::{checked, internal};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentPorts, ContentPortsFactory, check_upload_files, parse_args,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::get;
use speedyspec_php_serialize::{PhpKey, PhpValue};

/// One row of the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FoundPost {
    pub id: u64,
    pub title: String,
    pub kind: String,
    pub date: String,
    pub status: String,
}

/// The route's handler.
pub(crate) struct Find {
    pub(crate) ports: ContentPortsFactory,
}

impl Find {
    fn specs() -> Vec<ArgSpec> {
        vec![ArgSpec::new("ps", ArgType::String).default(Value::String(String::new()))]
    }
}

impl PlainRouteHandler for Find {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &Self::specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_upload_files(&p, call.user)?;
        if p.post_query.is_none() {
            return Ok(AdminReply::ok(Value::map([
                ("rows", Value::List(Vec::new())),
                (
                    "unavailable",
                    Value::List(vec![Value::String("posts".to_owned())]),
                ),
            ])));
        }
        let rows = find_posts(&p, args.str("ps").unwrap_or_default())?;
        let rows = rows
            .into_iter()
            .map(|row| {
                Value::map([
                    ("id", Value::Int(i64::try_from(row.id).unwrap_or(i64::MAX))),
                    ("title", Value::String(row.title)),
                    ("type", Value::String(row.kind)),
                    ("date", Value::String(row.date)),
                    ("status", Value::String(row.status)),
                ])
            })
            .collect();
        Ok(AdminReply::ok(Value::map([("rows", Value::List(rows))])))
    }
}

/// `wp_admin_find_posts( $search )`: the rows of the dialog.
pub(crate) fn find_posts(p: &ContentPorts, search: &str) -> Result<Vec<FoundPost>, AdminError> {
    let Some(query) = &p.post_query else {
        return Ok(Vec::new());
    };
    let h = p.helpers.as_ref();
    let types: Vec<_> = h
        .post_types()
        .into_iter()
        .filter(|t| t.public && t.name != "attachment")
        .collect();
    let text = |s: &str| PhpValue::Str(s.as_bytes().to_vec());
    let key = |s: &str| PhpKey::Str(s.as_bytes().to_vec());
    let mut args = vec![
        (
            key("post_type"),
            PhpValue::Array(
                types
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (PhpKey::Int(i as i64), text(&t.name)))
                    .collect(),
            ),
        ),
        (key("post_status"), text("any")),
        (key("posts_per_page"), PhpValue::Int(50)),
    ];
    if !search.is_empty() {
        args.push((key("s"), text(search)));
    }
    let posts = query
        .get_posts(PhpValue::Array(args))
        .or_else(|_| checked(p, Err(internal(p))))?;
    checked(p, Ok(()))?;

    let mut rows = Vec::new();
    // The status label carries over to a post of any other status: the previous row's, `""` for the first.
    let mut stat = String::new();
    let PhpValue::Array(posts) = posts else {
        return Ok(rows);
    };
    for (_, post) in &posts {
        let props = match post {
            PhpValue::Object { properties, .. } => properties,
            PhpValue::Array(items) => items,
            _ => continue,
        };
        let string = |name: &str| match get(props, name) {
            Some(PhpValue::Str(s)) => String::from_utf8_lossy(s).into_owned(),
            Some(PhpValue::Int(i)) => i.to_string(),
            _ => String::new(),
        };
        // `trim( $post->post_title ) ? $post->post_title : __( '(no title)' )`: "0" is falsy too.
        let raw_title = string("post_title");
        let trimmed = raw_title.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']);
        let title = if trimmed.is_empty() || trimmed == "0" {
            h.translate("(no title)")
        } else {
            raw_title
        };

        match string("post_status").as_str() {
            "publish" | "private" => stat = h.translate("Published"),
            "future" => stat = h.translate("Scheduled"),
            "pending" => stat = h.translate("Pending Review"),
            "draft" => stat = h.translate("Draft"),
            _ => {}
        }

        let date = string("post_date");
        let time = if date == "0000-00-00 00:00:00" {
            String::new()
        } else {
            h.mysql2date(&h.translate("Y/m/d"), &date, true)
        };

        let id = match get(props, "ID") {
            Some(PhpValue::Int(i)) => *i,
            Some(PhpValue::Str(s)) => String::from_utf8_lossy(s).trim().parse().unwrap_or(0),
            _ => 0,
        };
        let post_type = string("post_type");
        let kind = types
            .iter()
            .find(|t| t.name == post_type)
            .map(|t| t.singular_name.clone())
            .unwrap_or_default();
        rows.push(FoundPost {
            id: u64::try_from(id).unwrap_or(0),
            title,
            kind,
            date: time,
            status: stat.clone(),
        });
    }
    Ok(rows)
}

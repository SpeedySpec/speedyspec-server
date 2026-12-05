//! The journal's HTTP-facing routes (`ss-admin-api/v1/journal`): a thin adapter over [`Replay`] that reads the
//! request, checks it as WordPress's REST argument checks would, and shapes the answers.
//!
//! Patterns: Adapter (requests to the replay service), Factory (a [`Replay`] per request, or none when no journal
//! store is bound), Strategy (the clock is injected).

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName, UNAVAILABLE_CODE, unavailable_reply,
};
use speedyspec_admin_journal_contracts::{
    EntryId, EntryResult, EntryStatus, FieldDiff, JournalEntry, JournalError, MAX_ENTRIES,
    StoredEntry, format_rfc3339_ms,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

use crate::outcome::{error, error_with};
use crate::{Replay, Resolution, ResolveError};

/// Builds the request's replay; `None` when no journal store is bound.
pub type ReplayFactory = Rc<dyn Fn() -> Option<Replay>>;

/// The clock, UTC milliseconds.
type Now = Rc<dyn Fn() -> i64>;

const JOURNAL: &str = "ss-admin-api/journal";
const RESOLVE: &str = "ss-admin-api/journal-resolve";
const DISCARD: &str = "ss-admin-api/journal-discard";
/// The header naming the areas a list answer could not read.
const UNAVAILABLE_HEADER: &str = "X-SS-Admin-Unavailable";
const DEFAULT_PER_PAGE: u32 = 20;
const MAX_PER_PAGE: u32 = 100;

/// The journal's three routes, registered at the start of every request. Every route needs a signed-in user
/// (capability `read`); each also answers 401 itself when a call carries none.
pub fn journal_registrar(replay: ReplayFactory, now_ms: Rc<dyn Fn() -> i64>) -> Registrar {
    Rc::new(move |_pages, routes| {
        let route = |name: &str, pattern: &str, methods: Vec<RestMethod>, kind: Kind| AdminRoute {
            name: RouteName::new(name).expect("the journal's route names are valid"),
            route: pattern.into(),
            methods,
            handler: RouteHandler::Plain(Rc::new(JournalRoute {
                kind,
                replay: replay.clone(),
                now_ms: now_ms.clone(),
            })),
            capability: Some("read".into()),
            hooks: Vec::new(),
        };
        for route in [
            route(
                JOURNAL,
                "/journal",
                vec![RestMethod::Post, RestMethod::Get],
                Kind::Journal,
            ),
            route(
                RESOLVE,
                "/journal/(?P<id>[0-9a-f-]{36})/resolve",
                vec![RestMethod::Post],
                Kind::Resolve,
            ),
            route(
                DISCARD,
                "/journal/(?P<id>[0-9a-f-]{36})/discard",
                vec![RestMethod::Post],
                Kind::Discard,
            ),
        ] {
            // The journal's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

#[derive(Clone, Copy)]
enum Kind {
    Journal,
    Resolve,
    Discard,
}

struct JournalRoute {
    kind: Kind,
    replay: ReplayFactory,
    now_ms: Now,
}

impl PlainRouteHandler for JournalRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let Some(user) = call.user.filter(|user| *user > 0) else {
            return Ok(refusal(
                401,
                "rest_not_logged_in",
                "You are not currently logged in.",
            ));
        };
        let reading = call.method == RestMethod::Get;
        let Some(replay) = (self.replay)() else {
            return Ok(if reading {
                let mut reply = AdminReply::ok(Value::List(Vec::new()));
                reply
                    .headers
                    .push((UNAVAILABLE_HEADER.into(), "journal".into()));
                reply
            } else {
                unavailable_reply("journal")
            });
        };
        let now = (self.now_ms)();
        Ok(match self.kind {
            Kind::Journal if reading => list(&replay, user, call),
            Kind::Journal => submit(&replay, user, call, now),
            Kind::Resolve => resolve(&replay, user, call, now),
            Kind::Discard => discard(&replay, user, call, now),
        })
    }
}

/// An error answer: `{code, message, data: {status}}`.
fn refusal(status: u16, code: &str, message: &str) -> AdminReply {
    failure(status, error(code, message, status))
}

fn failure(status: u16, body: Value) -> AdminReply {
    AdminReply {
        status,
        body,
        headers: Vec::new(),
    }
}

/// `rest_invalid_param`, 400, naming `param`.
fn invalid_param(param: &str, why: &str) -> AdminReply {
    failure(
        400,
        error_with(
            "rest_invalid_param",
            &format!("Invalid parameter(s): {param}"),
            400,
            [
                ("params", Value::map([(param, Value::from(why))])),
                ("details", Value::List(Vec::new())),
            ],
        ),
    )
}

/// A [`ResolveError`] as the REST error it answers.
fn resolve_failure(failed: &ResolveError) -> AdminReply {
    match failed {
        ResolveError::NotFound => refusal(
            404,
            "ss_admin_journal_not_found",
            "No held journal entry has this id.",
        ),
        ResolveError::InProgress => refusal(
            409,
            "ss_admin_journal_in_progress",
            "The entry is being applied.",
        ),
        ResolveError::Conflict => refusal(
            409,
            "ss_admin_journal_conflict",
            "The merge still has conflicts.",
        ),
        ResolveError::Unresolved(fields) => failure(
            400,
            error_with(
                "ss_admin_journal_unresolved",
                "Some conflicting fields have no value.",
                400,
                [(
                    "fields",
                    Value::List(fields.iter().map(|f| Value::from(f.as_str())).collect()),
                )],
            ),
        ),
        ResolveError::Admin(AdminError::Handler {
            code,
            message,
            status,
        }) => refusal(*status, code, message),
        ResolveError::Admin(AdminError::Unavailable { area }) => failure(
            501,
            error_with(
                UNAVAILABLE_CODE,
                "This part of the admin is not available yet.",
                501,
                [("area", Value::from(area.as_str()))],
            ),
        ),
        ResolveError::Admin(_) => refusal(500, "ss_admin_journal_failed", "The journal failed."),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// POST journal

/// One request entry: parsed for replay, or already answered.
enum Slot {
    Parsed(usize),
    Answered(Value),
}

/// `POST journal`: replays the batch and answers `{results}` in request order.
fn submit(replay: &Replay, user: u64, call: &AdminCall, now_ms: i64) -> AdminReply {
    let Some(Value::List(raw)) = call.body.get("entries") else {
        return invalid_param("entries", "entries must be a list.");
    };
    if raw.len() > MAX_ENTRIES {
        return refusal(
            400,
            "ss_admin_journal_too_many",
            &format!("A batch holds at most {MAX_ENTRIES} entries."),
        );
    }
    let mut parsed: Vec<JournalEntry> = Vec::new();
    let slots: Vec<Slot> = raw
        .iter()
        .map(|value| match JournalEntry::from_value(value) {
            Ok(entry) => {
                parsed.push(entry);
                Slot::Parsed(parsed.len() - 1)
            }
            Err(failed) => Slot::Answered(unparsed(value, &failed, now_ms)),
        })
        .collect();
    let ids: Vec<String> = parsed.iter().map(|e| e.id.as_str().to_owned()).collect();
    let mut applied: Vec<Option<EntryResult>> = replay
        .apply(user, parsed, now_ms)
        .into_iter()
        .map(Some)
        .collect();
    let results = slots
        .into_iter()
        .map(|slot| match slot {
            Slot::Answered(value) => value,
            Slot::Parsed(index) => applied
                .get_mut(index)
                .and_then(Option::take)
                .map(|result| result.to_value())
                .unwrap_or_else(|| {
                    // `apply` answers every entry it is given; this guards the contract.
                    Value::map([
                        ("id", Value::from(ids[index].as_str())),
                        ("status", Value::from("failed")),
                        (
                            "error",
                            error(
                                "ss_admin_journal_failed",
                                "The entry was not answered.",
                                500,
                            ),
                        ),
                    ])
                }),
        })
        .collect();
    AdminReply::ok(Value::map([("results", Value::List(results))]))
}

/// The `failed` answer for an entry that did not parse. It is never stored: there is no trustworthy row to keep.
fn unparsed(value: &Value, failed: &JournalError, now_ms: i64) -> Value {
    let (code, message) = match failed {
        JournalError::Invalid(field) if field == "route" => (
            "ss_admin_journal_route",
            "The journal never replays this route.",
        ),
        _ => ("ss_admin_journal_invalid", "The entry is not valid."),
    };
    let id = match value.get("id") {
        Some(Value::String(text)) => Value::from(text.as_str()),
        _ => Value::Null,
    };
    Value::map([
        ("id", id),
        ("status", Value::from(EntryStatus::Failed.as_str())),
        ("asOf", Value::from(format_rfc3339_ms(now_ms))),
        ("error", error(code, message, 400)),
    ])
}

// ---------------------------------------------------------------------------------------------------------------
// GET journal

/// `GET journal`: the user's held entries, oldest first.
fn list(replay: &Replay, user: u64, call: &AdminCall) -> AdminReply {
    let statuses = match query_text(call, "status") {
        None => vec![EntryStatus::NeedsReview, EntryStatus::Refused],
        Some("needs-review") => vec![EntryStatus::NeedsReview],
        Some("refused") => vec![EntryStatus::Refused],
        Some(_) => {
            return invalid_param("status", "status must be needs-review or refused.");
        }
    };
    let page = match query_number(call, "page", 1, u32::MAX, 1) {
        Ok(page) => page,
        Err(reply) => return reply,
    };
    let per_page = match query_number(call, "per_page", 1, MAX_PER_PAGE, DEFAULT_PER_PAGE) {
        Ok(per_page) => per_page,
        Err(reply) => return reply,
    };
    // A page whose offset passes what a store can count answers empty, with the true total.
    let offset = u64::from(page - 1) * u64::from(per_page);
    let (page, per_page_asked) = if offset > u64::from(u32::MAX) {
        (1, 1)
    } else {
        (page, per_page)
    };
    let (rows, total) = match replay.held(user, &statuses, page, per_page_asked) {
        Ok((rows, total)) if offset > u64::from(u32::MAX) => {
            let _ = rows;
            (Vec::new(), total)
        }
        Ok(held) => held,
        Err(failed) => return resolve_failure(&failed),
    };
    let mut reply = AdminReply::ok(Value::List(rows.iter().map(listed).collect()));
    reply.headers.push(("X-WP-Total".into(), total.to_string()));
    reply.headers.push((
        "X-WP-TotalPages".into(),
        total.div_ceil(u64::from(per_page)).to_string(),
    ));
    reply
}

/// A request text parameter: `Some` only for a string.
fn query_text<'a>(call: &'a AdminCall, name: &str) -> Option<&'a str> {
    match call.query.get(name) {
        Some(Value::String(text)) => Some(text.as_str()),
        _ => None,
    }
}

/// An integer query parameter in `min..=max`, `default` when absent; a number or its decimal text.
fn query_number(
    call: &AdminCall,
    name: &str,
    min: u32,
    max: u32,
    default: u32,
) -> Result<u32, AdminReply> {
    let parsed = match call.query.get(name) {
        None | Some(Value::Null) => return Ok(default),
        Some(Value::Int(n)) => Some(*n),
        Some(Value::String(text)) => text.trim().parse::<i64>().ok(),
        Some(_) => None,
    };
    match parsed.and_then(|n| u32::try_from(n).ok()) {
        Some(n) if (min..=max).contains(&n) => Ok(n),
        _ => Err(invalid_param(
            name,
            &format!("{name} must be a whole number from {min} to {max}."),
        )),
    }
}

/// One held entry as the list shows it: `{id, route, params, createdAt, asOf, status, diff?, error?}`. The row's
/// status is authoritative over its stored result's.
fn listed(row: &StoredEntry) -> Value {
    let entry = &row.entry;
    let sent = entry.to_value();
    let mut fields = vec![
        ("id", Value::from(entry.id.as_str())),
        ("route", Value::from(entry.route.as_str())),
        ("params", sent.get("params").cloned().unwrap_or(Value::Null)),
        (
            "createdAt",
            Value::from(format_rfc3339_ms(entry.created_at_ms)),
        ),
        ("asOf", Value::from(format_rfc3339_ms(row.as_of_ms))),
        ("status", Value::from(row.status.as_str())),
    ];
    if let Some(result) = &row.result {
        if let Some(diff) = &result.diff {
            fields.push((
                "diff",
                Value::List(diff.iter().map(FieldDiff::to_value).collect()),
            ));
        }
        if let Some(error) = &result.error {
            fields.push(("error", error.clone()));
        }
    }
    Value::map(fields)
}

// ---------------------------------------------------------------------------------------------------------------
// POST journal/{id}/resolve and /discard

/// The entry id of the route's `id` path parameter.
fn path_id(call: &AdminCall) -> Result<EntryId, AdminReply> {
    match call.path_params.get("id") {
        Some(Value::String(text)) => EntryId::parse(text).ok(),
        _ => None,
    }
    .ok_or_else(|| resolve_failure(&ResolveError::NotFound))
}

/// `POST journal/{id}/resolve`: body `{action: "accept-merge"}` or `{values: {…}}`, one of the two.
fn resolve(replay: &Replay, user: u64, call: &AdminCall, now_ms: i64) -> AdminReply {
    let id = match path_id(call) {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    let resolution = match resolution(&call.body) {
        Ok(resolution) => resolution,
        Err(reply) => return reply,
    };
    match replay.resolve(user, &id, resolution, now_ms) {
        // An entry that stayed held (needs-review with its error) is still a 200.
        Ok(result) => AdminReply::ok(result.to_value()),
        Err(failed) => resolve_failure(&failed),
    }
}

fn resolution(body: &Value) -> Result<Resolution, AdminReply> {
    let present = |key: &str| !matches!(body.get(key), None | Some(Value::Null));
    match (present("action"), present("values")) {
        (true, false) => match body.get("action") {
            Some(Value::String(word)) if word == "accept-merge" => Ok(Resolution::AcceptMerge),
            _ => Err(invalid_param("action", "action must be accept-merge.")),
        },
        (false, true) => match body.get("values") {
            Some(Value::Map(map)) => Ok(Resolution::Values(
                map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            )),
            _ => Err(invalid_param("values", "values must be an object.")),
        },
        _ => Err(invalid_param(
            "action",
            "Send either action or values, not both and not neither.",
        )),
    }
}

/// `POST journal/{id}/discard`: answers `{id, status: "discarded"}`.
fn discard(replay: &Replay, user: u64, call: &AdminCall, now_ms: i64) -> AdminReply {
    let id = match path_id(call) {
        Ok(id) => id,
        Err(reply) => return reply,
    };
    match replay.discard(user, &id, now_ms) {
        Ok(result) => AdminReply::ok(Value::map([
            ("id", Value::from(result.id.as_str())),
            ("status", Value::from(EntryStatus::Discarded.as_str())),
        ])),
        Err(failed) => resolve_failure(&failed),
    }
}

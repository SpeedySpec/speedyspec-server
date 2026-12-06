//! What one entry's merge and run come to, and the WordPress-shaped errors a result carries.

use speedyspec_admin_contracts::{AdminError, AdminReply, UNAVAILABLE_CODE, UNAVAILABLE_MESSAGE};
use speedyspec_admin_journal_contracts::{
    EntryId, EntryResult, EntryStatus, FieldDiff, StoredEntry,
};
use speedyspec_operation_contracts::Value;

use crate::ResolveError;

/// Where an entry's merge and run (steps 5 and 6) left it; the record step settles the transaction from it.
pub(crate) enum Outcome {
    /// Held for the user's review: the diff is recorded and committed, nothing ran.
    Hold(Vec<FieldDiff>),
    /// A resolve that stops without running: the row goes back to `NeedsReview` with the diff, and the caller gets
    /// the error.
    Stop(ResolveError, Vec<FieldDiff>),
    /// A resolve that cannot go on (its merge step failed): rolled back, the row goes back to `NeedsReview` as it
    /// was, and the caller gets the held entry with this error.
    Keep(Value),
    /// The route answered below 400: recorded `applied` or `merged`, committed.
    Done {
        reply: AdminReply,
        diff: Vec<FieldDiff>,
    },
    /// Rolled back and held as `refused`: the journal cannot replay it yet.
    Refused {
        error: Value,
        reply: Option<AdminReply>,
        ran: bool,
    },
    /// Rolled back and recorded `failed`.
    Failed {
        error: Value,
        reply: Option<AdminReply>,
        ran: bool,
    },
}

impl Outcome {
    /// The outcome of an [`AdminError`]: `Unavailable` holds the entry as refused, anything else fails it.
    pub(crate) fn from_admin_error(error: &AdminError, ran: bool) -> Outcome {
        let value = admin_error(error);
        match error {
            AdminError::Unavailable { .. } => Outcome::Refused {
                error: value,
                reply: None,
                ran,
            },
            _ => Outcome::Failed {
                error: value,
                reply: None,
                ran,
            },
        }
    }

    /// The outcome of a route's reply: below 400 done; a 501 `ss_admin_unavailable` refused; anything else failed.
    pub(crate) fn from_reply(reply: AdminReply, diff: Vec<FieldDiff>) -> Outcome {
        if reply.status < 400 {
            return Outcome::Done { reply, diff };
        }
        let unavailable = reply.status == 501
            && matches!(reply.body.get("code"), Some(Value::String(code)) if code == UNAVAILABLE_CODE);
        let error = reply_error(&reply);
        if unavailable {
            Outcome::Refused {
                error,
                reply: Some(reply),
                ran: true,
            }
        } else {
            Outcome::Failed {
                error,
                reply: Some(reply),
                ran: true,
            }
        }
    }

    /// A failure of the journal's own, before anything ran.
    pub(crate) fn failed(error: Value) -> Outcome {
        Outcome::Failed {
            error,
            reply: None,
            ran: false,
        }
    }
}

/// `{code, message, data: {status, …extra}}`, as WordPress serves a `WP_Error`.
pub(crate) fn error_with<'a>(
    code: &str,
    message: &str,
    status: u16,
    extra: impl IntoIterator<Item = (&'a str, Value)>,
) -> Value {
    let mut data = vec![("status", Value::Int(i64::from(status)))];
    data.extend(extra);
    Value::map([
        ("code", Value::from(code)),
        ("message", Value::from(message)),
        ("data", Value::map(data)),
    ])
}

/// `{code, message, data: {status}}`.
pub(crate) fn error(code: &str, message: &str, status: u16) -> Value {
    error_with(code, message, status, [])
}

/// An [`AdminError`] as error JSON: a handler's error as it is; `Unavailable` as `ss_admin_unavailable` (501) with
/// `data.area`; anything else as `ss_admin_journal_failed` (400) with the error's text.
pub(crate) fn admin_error(failure: &AdminError) -> Value {
    match failure {
        AdminError::Handler {
            code,
            message,
            status,
        } => error(code, message, *status),
        AdminError::Unavailable { area } => error_with(
            UNAVAILABLE_CODE,
            UNAVAILABLE_MESSAGE,
            501,
            [("area", Value::from(area.as_str()))],
        ),
        other => error("ss_admin_journal_failed", &other.to_string(), 400),
    }
}

/// A failing reply as error JSON: its body when that already has a `code`, else `ss_admin_journal_failed` with the
/// reply's status.
pub(crate) fn reply_error(reply: &AdminReply) -> Value {
    if matches!(reply.body.get("code"), Some(Value::String(_))) {
        reply.body.clone()
    } else {
        error("ss_admin_journal_failed", "The route failed.", reply.status)
    }
}

/// The journal store's failure (`ss_admin_journal_store`, 500).
pub(crate) fn store_error() -> AdminError {
    AdminError::Handler {
        code: "ss_admin_journal_store".into(),
        message: "The journal could not save the entry.".into(),
        status: 500,
    }
}

/// A `failed` result carrying `error`.
pub(crate) fn failed(id: &EntryId, as_of_ms: i64, error: Value) -> EntryResult {
    EntryResult {
        id: id.clone(),
        status: EntryStatus::Failed,
        as_of_ms,
        result: None,
        diff: None,
        error: Some(error),
    }
}

/// A `refused` result carrying `error`: held, and retried when the entry is sent again.
pub(crate) fn refused(id: &EntryId, as_of_ms: i64, error: Value) -> EntryResult {
    EntryResult {
        status: EntryStatus::Refused,
        ..failed(id, as_of_ms, error)
    }
}

/// `duplicate`, the entry being applied by another request (`ss_admin_journal_in_progress`, 409).
pub(crate) fn in_progress(id: &EntryId, as_of_ms: i64) -> EntryResult {
    EntryResult {
        status: EntryStatus::Duplicate,
        ..failed(
            id,
            as_of_ms,
            error(
                "ss_admin_journal_in_progress",
                "The entry is being applied.",
                409,
            ),
        )
    }
}

/// A row's answer when it has no recorded result: its id, status and as-of time.
pub(crate) fn answer(row: &StoredEntry) -> EntryResult {
    EntryResult {
        id: row.entry.id.clone(),
        status: row.status,
        as_of_ms: row.as_of_ms,
        result: None,
        diff: None,
        error: None,
    }
}

/// A [`ResolveError`] as an entry's error JSON, for a batch, where entries answer results rather than errors.
pub(crate) fn resolve_error(failure: &ResolveError) -> Value {
    match failure {
        ResolveError::Admin(failure) => admin_error(failure),
        ResolveError::NotFound => error(
            "ss_admin_journal_not_found",
            "No held journal entry has this id.",
            404,
        ),
        ResolveError::InProgress => error(
            "ss_admin_journal_in_progress",
            "The entry is being applied.",
            409,
        ),
        ResolveError::Conflict => error(
            "ss_admin_journal_conflict",
            "The merge still has conflicts.",
            409,
        ),
        ResolveError::Unresolved(fields) => error_with(
            "ss_admin_journal_unresolved",
            "Some conflicting fields have no value.",
            400,
            [(
                "fields",
                Value::List(fields.iter().map(|f| Value::from(f.as_str())).collect()),
            )],
        ),
    }
}

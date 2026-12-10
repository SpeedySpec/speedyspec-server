//! The replay service: a user's offline journal entries applied as of their corrected time, merged field by field
//! with what changed meanwhile, held for review on conflict, and idempotent by entry id.

use std::collections::BTreeMap;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, RouteRegistry};
use speedyspec_admin_journal_contracts::{
    Claim, EntryBase, EntryId, EntryResult, EntryStatus, EntryTransaction, FieldDiff, FieldSources,
    JournalEntry, JournalError, JournalStore, PURGE_LIMIT, RETENTION_SECS, RouteRunner,
    StoredEntry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_text_diff_contracts::SequenceDiffer;

use crate::outcome::{
    Outcome, admin_error, answer, error, error_with, failed, in_progress, refused, resolve_error,
    store_error,
};
use crate::review::{Review, review};
use crate::{AsOfClock, WallClock, as_of_ms, merge_field, merged_value};

/// Where the journal logs its own failures (its store's and its transaction's): a client only sees the generic
/// `ss_admin_journal_store` error, so the cause is kept here.
pub type ErrorLog = Rc<dyn Fn(&str)>;

/// The methods an entry may replay, in the order a route's default is picked from.
const WRITE_METHODS: [RestMethod; 4] = [
    RestMethod::Post,
    RestMethod::Put,
    RestMethod::Patch,
    RestMethod::Delete,
];

/// The ports a [`Replay`] works through; each is replaceable.
pub struct ReplayPorts {
    /// Repository: the stored entries and their claims.
    pub store: Rc<dyn JournalStore>,
    /// Unit of Work: one entry's route run and its record commit or roll back together.
    pub transaction: Rc<dyn EntryTransaction>,
    /// Runs an admin route in-process as the entry's user, its capability checked at replay time.
    pub runner: Rc<dyn RouteRunner>,
    /// The registered admin routes, read for the method a route takes when the entry names none.
    pub routes: Rc<dyn RouteRegistry>,
    /// Registry of each route's field source, for the three-way merge.
    pub sources: Rc<dyn FieldSources>,
    /// The clock routes read; scoped to the entry's as-of time while it replays.
    pub clock: Rc<AsOfClock>,
    /// The wall clock: when a claim, a reclaim or a record happens, read at that moment (never the as-of clock, which
    /// answers the entry's time while it replays, nor the batch's receipt time, which an entry late in a long batch
    /// has long passed).
    pub wall_clock: WallClock,
    /// The line differ the long-text merge uses.
    pub differ: Rc<dyn SequenceDiffer>,
    /// Runs after every rollback of a route that ran: flushes the runtime object cache (R4), so nothing the
    /// rolled-back writes cached survives them.
    pub after_rollback: Rc<dyn Fn()>,
    /// Logs the journal's own failures, once where each is mapped to `ss_admin_journal_store`.
    pub log: ErrorLog,
}

/// How the user settles an entry held for review.
#[derive(Clone, Debug, PartialEq)]
pub enum Resolution {
    /// Take the merge as it stands; refused while any field conflicts.
    AcceptMerge,
    /// The user's values, over the merged ones; must name every conflicting field. Names outside the entry's
    /// `base` are ignored.
    Values(BTreeMap<String, Value>),
}

/// Why [`Replay::resolve`] or [`Replay::discard`] answered no result.
#[derive(Clone, Debug, PartialEq)]
pub enum ResolveError {
    /// No held entry of this user has the id (`ss_admin_journal_not_found`, 404).
    NotFound,
    /// Another request is applying the entry now (`ss_admin_journal_in_progress`, 409).
    InProgress,
    /// `accept-merge` with conflicts left (`ss_admin_journal_conflict`, 409).
    Conflict,
    /// The values leave these conflicting fields unresolved (`ss_admin_journal_unresolved`, 400, `data.fields`).
    Unresolved(Vec<String>),
    /// The journal's own failure, such as its store's (`ss_admin_journal_store`, 500).
    Admin(AdminError),
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::NotFound => f.write_str("no such held journal entry"),
            ResolveError::InProgress => f.write_str("the journal entry is being applied"),
            ResolveError::Conflict => f.write_str("the merge still has conflicts"),
            ResolveError::Unresolved(fields) => {
                write!(
                    f,
                    "conflicting fields left unresolved: {}",
                    fields.join(", ")
                )
            }
            ResolveError::Admin(failure) => failure.fmt(f),
        }
    }
}

impl std::error::Error for ResolveError {}

impl From<AdminError> for ResolveError {
    fn from(failure: AdminError) -> Self {
        ResolveError::Admin(failure)
    }
}

/// One entry's replay (steps 3–7): the entry, as whom, at what time, under which review.
struct Job<'a> {
    user: u64,
    entry: &'a JournalEntry,
    method: RestMethod,
    as_of_ms: i64,
    review: Review<'a>,
}

/// What the claim step decided.
enum Claimed {
    /// Newly claimed: replay the entry as sent.
    Fresh,
    /// A refused entry of this user, won back: replay it as stored.
    Retry(Box<StoredEntry>),
    /// Already known: this is the answer.
    Answer(Box<EntryResult>),
}

/// Template Method: [`Replay::apply`] runs each entry through fixed steps (validate, claim, as-of scope, begin, merge,
/// run, record) that each go through a replaceable port.
pub struct Replay {
    ports: ReplayPorts,
}

impl Replay {
    /// A replay over `ports`.
    pub fn new(ports: ReplayPorts) -> Self {
        Replay { ports }
    }

    /// Applies a batch for `user`, received at `received_ms`: purges expired rows (at most [`PURGE_LIMIT`]), then
    /// applies the entries in `(as_of_ms, id)` order. The results come back in the order the entries were given.
    ///
    /// `received_ms` corrects the entries' clock skew, and decides expiry and what the purge removes; claims and
    /// records are stamped with the wall clock when they happen.
    pub fn apply(
        &self,
        user: u64,
        entries: Vec<JournalEntry>,
        received_ms: i64,
    ) -> Vec<EntryResult> {
        // A failed purge only leaves old rows for the next batch.
        if let Err(failure) = self
            .ports
            .store
            .purge(received_ms - RETENTION_SECS * 1000, PURGE_LIMIT)
        {
            self.store_failure(&failure);
        }
        let mut order: Vec<(i64, usize)> = entries
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                (
                    as_of_ms(entry.created_at_ms, entry.client_now_ms, received_ms),
                    index,
                )
            })
            .collect();
        order.sort_by(|a, b| (a.0, &entries[a.1].id).cmp(&(b.0, &entries[b.1].id)));
        let mut results: Vec<Option<EntryResult>> = vec![None; entries.len()];
        for (as_of, index) in order {
            results[index] = Some(self.apply_entry(user, &entries[index], as_of, received_ms));
        }
        results.into_iter().flatten().collect()
    }

    /// Settles `user`'s entry `id`, held for review, with `resolution`, and replays it at its stored as-of time.
    ///
    /// When a field's current value changed since the diff was stored, the diff is merged again and the entry stays
    /// held (answered `needs-review`). A resolve that stops (stale, [`ResolveError::Conflict`],
    /// [`ResolveError::Unresolved`]) leaves the entry held, and so does one the journal cannot finish (its route
    /// refused, its store failing). A replayed resolve is never held again.
    pub fn resolve(
        &self,
        user: u64,
        id: &EntryId,
        resolution: Resolution,
    ) -> Result<EntryResult, ResolveError> {
        let row = self.held_row(user, id, &[EntryStatus::NeedsReview])?;
        let held = row.result.clone().unwrap_or_else(|| answer(&row));
        let stored = held.diff.clone().unwrap_or_default();
        let method = self.method(&row.entry);
        let job = Job {
            user,
            entry: &row.entry,
            method: *method.as_ref().unwrap_or(&RestMethod::Post),
            as_of_ms: row.as_of_ms,
            review: Review::Resolve {
                resolution: &resolution,
                stored: &stored,
            },
        };
        match method {
            Ok(_) => self.replay(&job),
            // The entry stays held: nothing about it changed, the route did.
            Err(failure) => self.keep_held(&job, failure),
        }
    }

    /// Drops `user`'s held entry `id`: it is kept as `discarded` (with its held result) until retention purges it,
    /// so a resend answers `duplicate`. Answers `{id, status: "discarded"}`.
    pub fn discard(&self, user: u64, id: &EntryId) -> Result<EntryResult, ResolveError> {
        let row = self.held_row(user, id, &[EntryStatus::NeedsReview, EntryStatus::Refused])?;
        let kept = row.result.clone().unwrap_or_else(|| answer(&row));
        self.ports
            .store
            .record(id, EntryStatus::Discarded, &kept, self.now())
            .map_err(|failure| self.store_failure(&failure))?;
        Ok(EntryResult {
            id: id.clone(),
            status: EntryStatus::Discarded,
            as_of_ms: row.as_of_ms,
            result: None,
            diff: None,
            error: None,
        })
    }

    /// `user`'s entries in `statuses`, oldest first by `(as-of time, id)`; `page` is 1-based. The second value is how
    /// many entries match in all.
    pub fn held(
        &self,
        user: u64,
        statuses: &[EntryStatus],
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<StoredEntry>, u64), ResolveError> {
        self.ports
            .store
            .held(user, statuses, page, per_page)
            .map_err(|failure| ResolveError::Admin(self.store_failure(&failure)))
    }

    /// The wall clock's time now.
    fn now(&self) -> i64 {
        (self.ports.wall_clock)()
    }

    /// Logs the journal's own `failure` and answers the generic store error a client sees.
    fn store_failure(&self, failure: &JournalError) -> AdminError {
        (self.ports.log)(&format!("speedyspec admin journal: {failure}"));
        store_error()
    }

    /// The fixed steps for one entry of a batch.
    fn apply_entry(
        &self,
        user: u64,
        entry: &JournalEntry,
        as_of: i64,
        received_ms: i64,
    ) -> EntryResult {
        let checked = self.validate(entry, as_of, received_ms);
        let (entry, as_of, checked) = match self.claim(user, entry, as_of) {
            Claimed::Answer(result) => return *result,
            Claimed::Fresh => (entry.clone(), as_of, checked),
            Claimed::Retry(row) => {
                let checked = self.validate(&row.entry, row.as_of_ms, received_ms);
                (row.entry, row.as_of_ms, checked)
            }
        };
        let method = match checked {
            Ok(method) => method,
            Err(failure) => {
                let result = failed(&entry.id, as_of, failure);
                return self
                    .record(&entry.id, result)
                    .unwrap_or_else(|e| refused(&entry.id, as_of, resolve_error(&e)));
            }
        };
        // An error here is the journal's own (its store's): never final, the entry is answered held.
        self.replay(&Job {
            user,
            entry: &entry,
            method,
            as_of_ms: as_of,
            review: Review::Apply(entry.review),
        })
        .unwrap_or_else(|e| refused(&entry.id, as_of, resolve_error(&e)))
    }

    /// Step 1: the method the entry replays with, or why it never replays.
    fn validate(
        &self,
        entry: &JournalEntry,
        as_of: i64,
        received_ms: i64,
    ) -> Result<RestMethod, Value> {
        let name = entry.route.as_str();
        let never = ["ss-admin-api/journal", "ss-admin-api/session"];
        if never.iter().any(|prefix| name.starts_with(prefix)) {
            return Err(error(
                "ss_admin_journal_route",
                "The journal never replays this route.",
                400,
            ));
        }
        let method = self.method(entry)?;
        if as_of < received_ms - RETENTION_SECS * 1000 {
            return Err(error(
                "ss_admin_journal_expired",
                "The entry is older than the journal keeps entries.",
                400,
            ));
        }
        Ok(method)
    }

    /// The entry's method, else the first of POST, PUT, PATCH and DELETE its route declares; a read-only method is
    /// refused. An unknown route takes POST: the runner answers it as unavailable.
    fn method(&self, entry: &JournalEntry) -> Result<RestMethod, Value> {
        let method = entry.params.method.or_else(|| {
            match self
                .ports
                .routes
                .routes()
                .into_iter()
                .find(|route| route.name == entry.route)
            {
                Some(route) => WRITE_METHODS
                    .into_iter()
                    .find(|method| route.methods.contains(method)),
                None => Some(RestMethod::Post),
            }
        });
        match method {
            Some(method) if WRITE_METHODS.contains(&method) => Ok(method),
            _ => Err(error(
                "ss_admin_journal_read_only",
                "The journal never replays a request that only reads.",
                400,
            )),
        }
    }

    /// Step 2: claims the entry's id for `user`, or answers for the row already there. A store failure answers the
    /// entry held (`refused`): nothing about it is known yet, so nothing is final.
    fn claim(&self, user: u64, entry: &JournalEntry, as_of: i64) -> Claimed {
        match self.ports.store.claim(entry, user, as_of, self.now()) {
            Ok(Claim::Claimed) => Claimed::Fresh,
            Ok(Claim::Existing(row)) => self.existing(user, &entry.id, as_of, row, true),
            Err(failure) => Claimed::Answer(Box::new(refused(
                &entry.id,
                as_of,
                admin_error(&self.store_failure(&failure)),
            ))),
        }
    }

    /// The answer for an id already stored: another user's is `id_taken` (nothing of it shown); one applying now is
    /// `duplicate` and in progress; a held one is its held result, except that a refused one is won back and
    /// retried once; a finished one is `duplicate` with its stored result.
    fn existing(
        &self,
        user: u64,
        id: &EntryId,
        as_of: i64,
        row: StoredEntry,
        retry: bool,
    ) -> Claimed {
        if row.user != user {
            return Claimed::Answer(Box::new(failed(
                id,
                as_of,
                error(
                    "ss_admin_journal_id_taken",
                    "Another entry already has this id.",
                    409,
                ),
            )));
        }
        match row.status {
            EntryStatus::Applying => Claimed::Answer(Box::new(in_progress(id, row.as_of_ms))),
            EntryStatus::Refused if retry => {
                match self
                    .ports
                    .store
                    .reclaim(id, user, &[EntryStatus::Refused], self.now())
                {
                    Ok(true) => Claimed::Retry(Box::new(row)),
                    Ok(false) => match self.ports.store.find(id) {
                        Ok(Some(now)) => self.existing(user, id, as_of, now, false),
                        Ok(None) => Claimed::Answer(Box::new(in_progress(id, row.as_of_ms))),
                        Err(failure) => {
                            self.store_failure(&failure);
                            Claimed::Answer(Box::new(in_progress(id, row.as_of_ms)))
                        }
                    },
                    Err(failure) => Claimed::Answer(Box::new(refused(
                        id,
                        as_of,
                        admin_error(&self.store_failure(&failure)),
                    ))),
                }
            }
            status if status.is_held() => Claimed::Answer(Box::new(EntryResult {
                status,
                ..row.result.clone().unwrap_or_else(|| answer(&row))
            })),
            _ => Claimed::Answer(Box::new(EntryResult {
                status: EntryStatus::Duplicate,
                ..row.result.clone().unwrap_or_else(|| answer(&row))
            })),
        }
    }

    /// Steps 3–7: as of the entry's time, inside one transaction, merge and run (a panic caught), then record.
    fn replay(&self, job: &Job<'_>) -> Result<EntryResult, ResolveError> {
        let _as_of = self.ports.clock.scope(job.as_of_ms);
        if let Err(failure) = self.ports.transaction.begin() {
            let error = admin_error(&self.store_failure(&failure));
            return self.not_settled(job, error);
        }
        let outcome =
            catch_unwind(AssertUnwindSafe(|| self.merge_and_run(job))).unwrap_or_else(|_| {
                Outcome::Failed {
                    error: error(
                        "ss_admin_journal_panic",
                        "The route stopped unexpectedly.",
                        500,
                    ),
                    reply: None,
                    ran: true,
                }
            });
        self.settle(job, outcome)
    }

    /// Steps 5 and 6: merges the offline edit when the entry has a `base`, holds it when the review says so, else
    /// runs the route with the merged body.
    fn merge_and_run(&self, job: &Job<'_>) -> Outcome {
        let mut call = AdminCall {
            route: job.entry.route.clone(),
            method: job.method,
            path_params: job.entry.params.path.clone(),
            query: job.entry.params.query.clone(),
            body: job.entry.params.body.clone(),
            user: Some(job.user),
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        let mut diff = Vec::new();
        if let Some(base) = &job.entry.base {
            diff = match self.merge(base, &mut call) {
                Ok(diff) => diff,
                // A held entry stays held when its merge can no longer be made, or is refused for now (its route
                // gone, a later release's): the user sees why, and the stored diff is kept.
                Err(outcome) => match (*outcome, &job.review) {
                    (
                        Outcome::Failed { error, .. } | Outcome::Refused { error, .. },
                        Review::Resolve { .. },
                    ) => {
                        return Outcome::Keep(error);
                    }
                    (outcome, _) => return outcome,
                },
            };
            if let Some(stop) = review(&job.review, &mut diff, &mut call.body) {
                return stop;
            }
        }
        match self.ports.runner.run(&call) {
            Ok(reply) => Outcome::from_reply(reply, diff),
            Err(failure) => Outcome::from_admin_error(&failure, true),
        }
    }

    /// Step 5: the three-way merge of each `base` field against its current value, written into `call.body`. Body
    /// fields outside `base` that the source knows take their current value, so other people's changes survive.
    fn merge(
        &self,
        base: &EntryBase,
        call: &mut AdminCall,
    ) -> Result<Vec<FieldDiff>, Box<Outcome>> {
        // An unknown route is unavailable (it may arrive in a later release), whatever its base.
        if !self
            .ports
            .routes
            .routes()
            .iter()
            .any(|route| route.name == call.route)
        {
            return Err(Box::new(Outcome::from_admin_error(
                &AdminError::Unavailable {
                    area: "route".into(),
                },
                false,
            )));
        }
        let Some(source) = self.ports.sources.source(&call.route) else {
            return Err(Box::new(Outcome::Refused {
                error: error(
                    "ss_admin_journal_unmergeable",
                    "This route cannot merge offline edits yet.",
                    501,
                ),
                reply: None,
                ran: false,
            }));
        };
        if base.resource != source.resource(call) {
            return Err(Box::new(Outcome::failed(error(
                "ss_admin_journal_resource",
                "The entry's base is not the resource the route edits.",
                400,
            ))));
        }
        let Value::Map(body) = &call.body else {
            return Err(Box::new(Outcome::failed(error(
                "ss_admin_journal_invalid",
                "The entry's body is not an object.",
                400,
            ))));
        };
        let missing: Vec<Value> = base
            .fields
            .keys()
            .filter(|name| !body.contains_key(name.as_str()))
            .map(|name| Value::from(name.as_str()))
            .collect();
        if !missing.is_empty() {
            return Err(Box::new(Outcome::failed(error_with(
                "ss_admin_journal_invalid",
                "The entry's base names fields its body does not send.",
                400,
                [("fields", Value::List(missing))],
            ))));
        }
        let mut names: Vec<String> = base.fields.keys().cloned().collect();
        names.extend(
            body.keys()
                .filter(|name| !base.fields.contains_key(*name))
                .cloned(),
        );
        let current = source
            .current(call, &names)
            .map_err(|failure| Box::new(Outcome::from_admin_error(&failure, false)))?;
        // Never merge against an absent value: a base field the source cannot read fails the entry.
        let unread: Vec<Value> = base
            .fields
            .keys()
            .filter(|name| !current.contains_key(name.as_str()))
            .map(|name| Value::from(name.as_str()))
            .collect();
        if !unread.is_empty() {
            return Err(Box::new(Outcome::failed(error_with(
                "ss_admin_journal_resource",
                "The resource has no current value for fields the entry's base names.",
                400,
                [("fields", Value::List(unread))],
            ))));
        }
        let diff: Vec<FieldDiff> = base
            .fields
            .iter()
            .map(|(name, seen)| {
                merge_field(
                    name,
                    seen,
                    &current[name.as_str()],
                    body.get(name.as_str()).unwrap_or(&Value::Null),
                    source.long_text(name),
                    self.ports.differ.as_ref(),
                )
            })
            .collect();
        if let Value::Map(body) = &mut call.body {
            for field in &diff {
                if let Some(merged) = &field.merged {
                    body.insert(field.name.clone(), merged.clone());
                }
            }
            for (name, now) in &current {
                if !base.fields.contains_key(name) && body.contains_key(name.as_str()) {
                    body.insert(name.clone(), now.clone());
                }
            }
        }
        Ok(diff)
    }

    /// Step 7: ends the transaction as the outcome says and records the result. A failing record or commit rolls
    /// back and is never final ([`Replay::not_settled`]).
    fn settle(&self, job: &Job<'_>, outcome: Outcome) -> Result<EntryResult, ResolveError> {
        let id = &job.entry.id;
        let held = |diff: Vec<FieldDiff>| EntryResult {
            id: id.clone(),
            status: EntryStatus::NeedsReview,
            as_of_ms: job.as_of_ms,
            result: None,
            diff: Some(diff),
            error: None,
        };
        let (result, stop) = match outcome {
            Outcome::Hold(diff) => (held(diff), None),
            Outcome::Stop(stop, diff) => (held(diff), Some(stop)),
            Outcome::Done { reply, diff } => {
                let merged = merged_value(&diff);
                (
                    EntryResult {
                        id: id.clone(),
                        status: if merged {
                            EntryStatus::Merged
                        } else {
                            EntryStatus::Applied
                        },
                        as_of_ms: job.as_of_ms,
                        result: Some(reply),
                        diff: merged.then_some(diff),
                        error: None,
                    },
                    None,
                )
            }
            Outcome::Keep(error) => {
                self.ports.transaction.rollback();
                return self.keep_held(job, error);
            }
            // A resolve the route refuses stays held for review, its stored diff kept.
            Outcome::Refused { error, ran, .. } if matches!(job.review, Review::Resolve { .. }) => {
                self.roll_back(ran);
                return self.keep_held(job, error);
            }
            Outcome::Refused { error, reply, ran } => {
                return self.undo(job, EntryStatus::Refused, error, reply, ran);
            }
            Outcome::Failed { error, reply, ran } => {
                return self.undo(job, EntryStatus::Failed, error, reply, ran);
            }
        };
        let saved = self
            .ports
            .store
            .record(id, result.status, &result, self.now())
            .and_then(|()| self.ports.transaction.commit());
        if let Err(failure) = saved {
            self.roll_back(true);
            let error = admin_error(&self.store_failure(&failure));
            return self.not_settled(job, error);
        }
        match stop {
            Some(stop) => Err(stop),
            None => Ok(result),
        }
    }

    /// The journal's own failure (a transaction that would not begin or commit, a record that failed) is never final:
    /// an applied entry is recorded `refused` with `error`, so a resend retries it (R8); a resolved one stays held for
    /// review. When even that record fails, the row keeps its `Applying` claim until [`CLAIM_TTL_SECS`] lets a resend
    /// take it over, and the store's error is answered.
    ///
    /// [`CLAIM_TTL_SECS`]: speedyspec_admin_journal_contracts::CLAIM_TTL_SECS
    fn not_settled(&self, job: &Job<'_>, error: Value) -> Result<EntryResult, ResolveError> {
        match job.review {
            Review::Resolve { .. } => self.keep_held(job, error),
            Review::Apply(_) => {
                self.record(&job.entry.id, refused(&job.entry.id, job.as_of_ms, error))
            }
        }
    }

    /// Rolls the entry's transaction back, flushing the runtime cache when the route `ran`.
    fn roll_back(&self, ran: bool) {
        self.ports.transaction.rollback();
        if ran {
            (self.ports.after_rollback)();
        }
    }

    /// Records the resolved entry back to `NeedsReview` with its stored diff, outside a transaction, and answers it
    /// held with `error`: the reason the resolve could not go on.
    fn keep_held(&self, job: &Job<'_>, error: Value) -> Result<EntryResult, ResolveError> {
        let stored = match &job.review {
            Review::Resolve { stored, .. } => stored.to_vec(),
            Review::Apply(_) => Vec::new(),
        };
        let held = EntryResult {
            id: job.entry.id.clone(),
            status: EntryStatus::NeedsReview,
            as_of_ms: job.as_of_ms,
            result: None,
            diff: Some(stored),
            error: None,
        };
        let held = self.record(&job.entry.id, held)?;
        Ok(EntryResult {
            error: Some(error),
            ..held
        })
    }

    /// Rolls the entry's transaction back (flushing the runtime cache when the route ran) and records it `status`
    /// with `error` outside the transaction.
    fn undo(
        &self,
        job: &Job<'_>,
        status: EntryStatus,
        error: Value,
        reply: Option<AdminReply>,
        ran: bool,
    ) -> Result<EntryResult, ResolveError> {
        self.roll_back(ran);
        let result = EntryResult {
            id: job.entry.id.clone(),
            status,
            as_of_ms: job.as_of_ms,
            result: reply,
            diff: None,
            error: Some(error),
        };
        self.record(&job.entry.id, result)
    }

    /// Records `result` outside a transaction, stamped with the wall clock now, and answers it.
    fn record(&self, id: &EntryId, result: EntryResult) -> Result<EntryResult, ResolveError> {
        self.ports
            .store
            .record(id, result.status, &result, self.now())
            .map_err(|failure| ResolveError::Admin(self.store_failure(&failure)))?;
        Ok(result)
    }

    /// `user`'s row `id` in one of `statuses`, won for this request (moved to `Applying`). Another user's row, or one
    /// in another status, is [`ResolveError::NotFound`]; one being applied now is [`ResolveError::InProgress`].
    ///
    /// Limit: a same-user `Applying` row whose claim went stale (its request died) also answers `InProgress`, until a
    /// resend of the entry re-claims it ([`JournalStore::claim`] takes over stale claims; resolve does not).
    fn held_row(
        &self,
        user: u64,
        id: &EntryId,
        statuses: &[EntryStatus],
    ) -> Result<StoredEntry, ResolveError> {
        let store = &self.ports.store;
        let row = store
            .find(id)
            .map_err(|failure| self.store_failure(&failure))?
            .filter(|row| row.user == user)
            .ok_or(ResolveError::NotFound)?;
        if row.status == EntryStatus::Applying {
            return Err(ResolveError::InProgress);
        }
        if !statuses.contains(&row.status) {
            return Err(ResolveError::NotFound);
        }
        let won = store
            .reclaim(id, user, statuses, self.now())
            .map_err(|failure| self.store_failure(&failure))?;
        if won {
            Ok(row)
        } else {
            Err(ResolveError::InProgress)
        }
    }
}

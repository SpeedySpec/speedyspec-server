//! Fakes for the replay tests: an in-memory journal store, a transaction that snapshots and restores the notes and
//! the store, a route registry, a runner that checks a capability against a fake identity, and test routes.

#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, RouteHandler, RouteName,
    RouteRegistry, unavailable_reply,
};
use speedyspec_admin_journal::{AsOfClock, MemoryFieldSources, Replay, ReplayPorts};
use speedyspec_admin_journal_contracts::{
    AdminClock, CLAIM_TTL_SECS, Claim, EntryBase, EntryId, EntryParams, EntryResult, EntryStatus,
    EntryTransaction, FieldSource, FieldSources, JournalEntry, JournalError, JournalStore,
    ReviewMode, RouteRunner, StoredEntry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_text_diff::HordeSequenceDiffer;

/// 2026-12-03T08:00:00Z: when the batches arrive.
pub const RECEIVED: i64 = 1_796_284_800_000;
/// The user who sends the entries.
pub const ALICE: u64 = 1;
/// Another user.
pub const BOB: u64 = 2;

/// The note route's name.
pub const NOTE: &str = "ss-admin-api/test-note";
/// A route that only reads.
pub const READ: &str = "ss-admin-api/test-read";
/// A route with no field source.
pub const PLAIN: &str = "ss-admin-api/test-plain";

/// Entry id number `n`.
pub fn id(n: u32) -> EntryId {
    EntryId::parse(&format!("00000000-0000-4000-8000-{n:012}")).unwrap()
}

pub fn s(text: &str) -> Value {
    Value::from(text)
}

pub fn route(name: &str) -> RouteName {
    RouteName::new(name).unwrap()
}

// ---------------------------------------------------------------------------------------------------------------
// The journal store.

#[derive(Default)]
pub struct MemoryJournalStore {
    pub rows: RefCell<BTreeMap<EntryId, StoredEntry>>,
    pub purges: RefCell<Vec<(i64, u32)>>,
    /// How many of the next records fail (a database that went away).
    pub failing_records: Cell<u32>,
}

impl MemoryJournalStore {
    pub fn row(&self, id: &EntryId) -> Option<StoredEntry> {
        self.rows.borrow().get(id).cloned()
    }

    /// Puts a row in place as if an earlier request had stored it.
    pub fn put(&self, stored: StoredEntry) {
        self.rows
            .borrow_mut()
            .insert(stored.entry.id.clone(), stored);
    }
}

impl JournalStore for MemoryJournalStore {
    fn claim(
        &self,
        entry: &JournalEntry,
        user: u64,
        as_of_ms: i64,
        now_ms: i64,
    ) -> Result<Claim, JournalError> {
        let mut rows = self.rows.borrow_mut();
        if let Some(existing) = rows.get(&entry.id) {
            let stale = existing.status == EntryStatus::Applying
                && existing.user == user
                && existing.updated_ms < now_ms - CLAIM_TTL_SECS * 1000;
            if !stale {
                return Ok(Claim::Existing(existing.clone()));
            }
        }
        rows.insert(
            entry.id.clone(),
            StoredEntry {
                entry: entry.clone(),
                user,
                as_of_ms,
                status: EntryStatus::Applying,
                result: None,
                received_ms: now_ms,
                updated_ms: now_ms,
            },
        );
        Ok(Claim::Claimed)
    }

    fn record(
        &self,
        id: &EntryId,
        status: EntryStatus,
        result: &EntryResult,
        now_ms: i64,
    ) -> Result<(), JournalError> {
        if self.failing_records.get() > 0 {
            self.failing_records.set(self.failing_records.get() - 1);
            return Err(JournalError::Store("the record was refused".into()));
        }
        let mut rows = self.rows.borrow_mut();
        let row = rows
            .get_mut(id)
            .ok_or_else(|| JournalError::Store("no such row".into()))?;
        row.status = status;
        row.result = Some(result.clone());
        row.updated_ms = now_ms;
        Ok(())
    }

    fn find(&self, id: &EntryId) -> Result<Option<StoredEntry>, JournalError> {
        Ok(self.rows.borrow().get(id).cloned())
    }

    fn reclaim(
        &self,
        id: &EntryId,
        user: u64,
        from: &[EntryStatus],
        now_ms: i64,
    ) -> Result<bool, JournalError> {
        let mut rows = self.rows.borrow_mut();
        match rows.get_mut(id) {
            Some(row) if row.user == user && from.contains(&row.status) => {
                row.status = EntryStatus::Applying;
                row.updated_ms = now_ms;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn held(
        &self,
        user: u64,
        statuses: &[EntryStatus],
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<StoredEntry>, u64), JournalError> {
        let mut all: Vec<StoredEntry> = self
            .rows
            .borrow()
            .values()
            .filter(|row| row.user == user && statuses.contains(&row.status))
            .cloned()
            .collect();
        all.sort_by(|a, b| (a.as_of_ms, &a.entry.id).cmp(&(b.as_of_ms, &b.entry.id)));
        let total = all.len() as u64;
        let skip = (u64::from(page.saturating_sub(1)) * u64::from(per_page)).min(usize::MAX as u64)
            as usize;
        Ok((
            all.into_iter().skip(skip).take(per_page as usize).collect(),
            total,
        ))
    }

    fn purge(&self, older_than_ms: i64, limit: u32) -> Result<u64, JournalError> {
        self.purges.borrow_mut().push((older_than_ms, limit));
        Ok(0)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The notes the test route edits, and the transaction over them and the store.

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub content: String,
}

pub type Notes = RefCell<BTreeMap<u64, Note>>;

/// The notes and the store's rows as they were at `begin`.
type Snapshot = (BTreeMap<u64, Note>, BTreeMap<EntryId, StoredEntry>);

pub struct FakeTransaction {
    pub notes: Rc<Notes>,
    pub store: Rc<MemoryJournalStore>,
    pub events: RefCell<Vec<&'static str>>,
    /// `begin` fails (and opens nothing).
    pub fail_begin: Cell<bool>,
    /// `commit` fails (and leaves the transaction open, for a rollback).
    pub fail_commit: Cell<bool>,
    snapshot: RefCell<Option<Snapshot>>,
}

impl FakeTransaction {
    pub fn events(&self) -> Vec<&'static str> {
        self.events.borrow().clone()
    }
}

impl EntryTransaction for FakeTransaction {
    fn begin(&self) -> Result<(), JournalError> {
        assert!(
            self.snapshot.borrow().is_none(),
            "a transaction is already open"
        );
        self.events.borrow_mut().push("begin");
        if self.fail_begin.get() {
            return Err(JournalError::Store("begin was refused".into()));
        }
        *self.snapshot.borrow_mut() = Some((
            self.notes.borrow().clone(),
            self.store.rows.borrow().clone(),
        ));
        Ok(())
    }

    fn commit(&self) -> Result<(), JournalError> {
        self.events.borrow_mut().push("commit");
        if self.fail_commit.get() {
            return Err(JournalError::Store("commit was refused".into()));
        }
        self.snapshot
            .borrow_mut()
            .take()
            .ok_or_else(|| JournalError::Store("no transaction".into()))?;
        Ok(())
    }

    fn rollback(&self) {
        self.events.borrow_mut().push("rollback");
        if let Some((notes, rows)) = self.snapshot.borrow_mut().take() {
            *self.notes.borrow_mut() = notes;
            *self.store.rows.borrow_mut() = rows;
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Routes, the identity and the runner.

#[derive(Default)]
pub struct MemoryRoutes {
    routes: RefCell<Vec<AdminRoute>>,
}

impl RouteRegistry for MemoryRoutes {
    fn register(&self, route: AdminRoute) -> Result<(), AdminError> {
        let mut routes = self.routes.borrow_mut();
        routes.retain(|r| r.name != route.name);
        routes.push(route);
        Ok(())
    }

    fn unregister(&self, name: &RouteName) -> bool {
        let mut routes = self.routes.borrow_mut();
        let before = routes.len();
        routes.retain(|r| &r.name != name);
        before != routes.len()
    }

    fn routes(&self) -> Vec<AdminRoute> {
        self.routes.borrow().clone()
    }

    fn generation(&self) -> u64 {
        0
    }
}

/// The capabilities each user holds.
#[derive(Default)]
pub struct FakeIdentity {
    pub caps: RefCell<BTreeMap<u64, BTreeSet<String>>>,
}

impl FakeIdentity {
    pub fn grant(&self, user: u64, cap: &str) {
        self.caps
            .borrow_mut()
            .entry(user)
            .or_default()
            .insert(cap.into());
    }

    pub fn revoke(&self, user: u64, cap: &str) {
        if let Some(caps) = self.caps.borrow_mut().get_mut(&user) {
            caps.remove(cap);
        }
    }

    fn can(&self, user: Option<u64>, cap: &str) -> bool {
        user.is_some_and(|user| {
            self.caps
                .borrow()
                .get(&user)
                .is_some_and(|caps| caps.contains(cap))
        })
    }
}

/// Runs plain routes by name, checking the route's capability as the call's user now.
pub struct FakeRunner {
    pub routes: Rc<MemoryRoutes>,
    pub identity: Rc<FakeIdentity>,
    pub calls: RefCell<Vec<AdminCall>>,
}

impl RouteRunner for FakeRunner {
    fn run(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.calls.borrow_mut().push(call.clone());
        let route = self
            .routes
            .routes()
            .into_iter()
            .find(|route| route.name == call.route)
            .ok_or_else(|| AdminError::Unavailable {
                area: "route".into(),
            })?;
        if !route.methods.contains(&call.method) {
            return Err(AdminError::InvalidRoute("method".into()));
        }
        if let Some(cap) = &route.capability
            && !self.identity.can(call.user, cap)
        {
            return Err(AdminError::Handler {
                code: "rest_forbidden".into(),
                message: "Sorry, you are not allowed to do that.".into(),
                status: 403,
            });
        }
        match &route.handler {
            RouteHandler::Plain(handler) => handler.handle(call),
            RouteHandler::Operation(_) => Err(AdminError::Unavailable {
                area: "operations".into(),
            }),
        }
    }
}

/// How the note route behaves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Normal,
    /// Writes, then answers 500.
    FailAfterWrite,
    /// Writes, then panics.
    Panic,
    /// Answers 501 `ss_admin_unavailable`.
    Unavailable,
}

/// `POST /test/notes/(?P<id>\d+)`, body `{title, content}`.
pub struct NoteRoute {
    pub notes: Rc<Notes>,
    pub clock: Rc<AsOfClock>,
    pub mode: Cell<Mode>,
    /// `(note id, clock.now_ms())` per run.
    pub runs: RefCell<Vec<(u64, i64)>>,
    /// Runs once inside the next run, before the write (a second request arriving meanwhile).
    pub during: RefCell<Option<Box<dyn FnOnce()>>>,
}

fn note_id(call: &AdminCall) -> u64 {
    match call.path_params.get("id") {
        Some(Value::Int(n)) => *n as u64,
        Some(Value::String(text)) => text.parse().unwrap_or(0),
        _ => 0,
    }
}

impl PlainRouteHandler for NoteRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let id = note_id(call);
        self.runs.borrow_mut().push((id, self.clock.now_ms()));
        let during = self.during.borrow_mut().take();
        if let Some(during) = during {
            during();
        }
        if self.mode.get() == Mode::Unavailable {
            return Ok(unavailable_reply("notes"));
        }
        {
            let mut notes = self.notes.borrow_mut();
            let note = notes.entry(id).or_insert(Note {
                title: String::new(),
                content: String::new(),
            });
            if let Some(Value::String(title)) = call.body.get("title") {
                note.title = title.clone();
            }
            if let Some(Value::String(content)) = call.body.get("content") {
                note.content = content.clone();
            }
        }
        match self.mode.get() {
            Mode::FailAfterWrite => Ok(AdminReply {
                status: 500,
                body: Value::map([
                    ("code", s("note_broken")),
                    ("message", s("The second write failed.")),
                    ("data", Value::map([("status", Value::Int(500))])),
                ]),
                headers: Vec::new(),
            }),
            Mode::Panic => panic!("the note route panicked"),
            _ => {
                let note = self.notes.borrow()[&id].clone();
                Ok(AdminReply::ok(Value::map([
                    ("id", Value::Int(id as i64)),
                    ("title", s(&note.title)),
                    ("content", s(&note.content)),
                ])))
            }
        }
    }
}

/// Reads the notes: resource `note:<id>`, `content` long text.
pub struct NoteSource {
    pub notes: Rc<Notes>,
}

impl FieldSource for NoteSource {
    fn resource(&self, call: &AdminCall) -> String {
        format!("note:{}", note_id(call))
    }

    fn current(
        &self,
        call: &AdminCall,
        fields: &[String],
    ) -> Result<BTreeMap<String, Value>, AdminError> {
        let notes = self.notes.borrow();
        let Some(note) = notes.get(&note_id(call)) else {
            return Ok(BTreeMap::new());
        };
        Ok(fields
            .iter()
            .filter_map(|field| match field.as_str() {
                "title" => Some((field.clone(), s(&note.title))),
                "content" => Some((field.clone(), s(&note.content))),
                _ => None,
            })
            .collect())
    }

    fn long_text(&self, field: &str) -> bool {
        field == "content"
    }
}

/// Answers 200 `{}`.
pub struct OkRoute;

impl PlainRouteHandler for OkRoute {
    fn handle(&self, _call: &AdminCall) -> Result<AdminReply, AdminError> {
        Ok(AdminReply::ok(Value::map(Vec::<(String, Value)>::new())))
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The world.

pub struct World {
    pub store: Rc<MemoryJournalStore>,
    pub transaction: Rc<FakeTransaction>,
    pub routes: Rc<MemoryRoutes>,
    pub identity: Rc<FakeIdentity>,
    pub runner: Rc<FakeRunner>,
    pub sources: Rc<MemoryFieldSources>,
    pub clock: Rc<AsOfClock>,
    pub notes: Rc<Notes>,
    pub note_route: Rc<NoteRoute>,
    pub flushes: Rc<Cell<u32>>,
    /// The wall clock claims and records are stamped with.
    pub wall: Rc<Cell<i64>>,
    /// What the replay logged.
    pub logs: Rc<RefCell<Vec<String>>>,
    pub replay: Rc<Replay>,
}

impl World {
    pub fn new() -> World {
        let store = Rc::new(MemoryJournalStore::default());
        let notes: Rc<Notes> = Rc::new(RefCell::new(BTreeMap::new()));
        notes.borrow_mut().insert(
            7,
            Note {
                title: "Hello".into(),
                content: "one\ntwo\nthree\n".into(),
            },
        );
        let transaction = Rc::new(FakeTransaction {
            notes: notes.clone(),
            store: store.clone(),
            events: RefCell::new(Vec::new()),
            fail_begin: Cell::new(false),
            fail_commit: Cell::new(false),
            snapshot: RefCell::new(None),
        });
        let clock = Rc::new(AsOfClock::new(Rc::new(|| RECEIVED + 5_000)));
        let routes = Rc::new(MemoryRoutes::default());
        let note_route = Rc::new(NoteRoute {
            notes: notes.clone(),
            clock: clock.clone(),
            mode: Cell::new(Mode::Normal),
            runs: RefCell::new(Vec::new()),
            during: RefCell::new(None),
        });
        routes
            .register(AdminRoute {
                name: route(NOTE),
                route: "/test/notes/(?P<id>\\d+)".into(),
                methods: vec![RestMethod::Post],
                handler: RouteHandler::Plain(note_route.clone()),
                capability: Some("edit_posts".into()),
                hooks: Vec::new(),
            })
            .unwrap();
        routes
            .register(AdminRoute {
                name: route(READ),
                route: "/test/read".into(),
                methods: vec![RestMethod::Get],
                handler: RouteHandler::Plain(Rc::new(OkRoute)),
                capability: None,
                hooks: Vec::new(),
            })
            .unwrap();
        routes
            .register(AdminRoute {
                name: route(PLAIN),
                route: "/test/plain".into(),
                methods: vec![RestMethod::Get, RestMethod::Put, RestMethod::Delete],
                handler: RouteHandler::Plain(Rc::new(OkRoute)),
                capability: None,
                hooks: Vec::new(),
            })
            .unwrap();
        let identity = Rc::new(FakeIdentity::default());
        identity.grant(ALICE, "edit_posts");
        identity.grant(BOB, "edit_posts");
        let runner = Rc::new(FakeRunner {
            routes: routes.clone(),
            identity: identity.clone(),
            calls: RefCell::new(Vec::new()),
        });
        let sources = Rc::new(MemoryFieldSources::default());
        sources.register(
            route(NOTE),
            Rc::new(NoteSource {
                notes: notes.clone(),
            }),
        );
        let flushes = Rc::new(Cell::new(0));
        let wall = Rc::new(Cell::new(RECEIVED));
        let logs = Rc::new(RefCell::new(Vec::new()));
        let replay = Rc::new(replay_over(
            &store,
            &transaction,
            &runner,
            &routes,
            &sources,
            &clock,
            &flushes,
            &wall,
            &logs,
        ));
        World {
            store,
            transaction,
            routes,
            identity,
            runner,
            sources,
            clock,
            notes,
            note_route,
            flushes,
            wall,
            logs,
            replay,
        }
    }

    /// A new replay over this world's ports (the routes' replay factory builds one per request).
    pub fn new_replay(&self) -> Replay {
        replay_over(
            &self.store,
            &self.transaction,
            &self.runner,
            &self.routes,
            &self.sources,
            &self.clock,
            &self.flushes,
            &self.wall,
            &self.logs,
        )
    }

    pub fn note(&self, id: u64) -> Note {
        self.notes.borrow()[&id].clone()
    }

    /// Sets note `id` as someone else saved it meanwhile.
    pub fn set_note(&self, id: u64, title: &str, content: &str) {
        self.notes.borrow_mut().insert(
            id,
            Note {
                title: title.into(),
                content: content.into(),
            },
        );
    }

    /// Applies `entries` for `user`, received at [`RECEIVED`].
    pub fn apply(&self, user: u64, entries: Vec<JournalEntry>) -> Vec<EntryResult> {
        self.replay.apply(user, entries, RECEIVED)
    }

    pub fn apply_one(&self, user: u64, entry: JournalEntry) -> EntryResult {
        let mut results = self.apply(user, vec![entry]);
        assert_eq!(results.len(), 1);
        results.remove(0)
    }
}

/// A replay over these ports: the rollback counted in `flushes`, the wall clock read from `wall`, logs kept in `logs`.
#[allow(clippy::too_many_arguments)]
fn replay_over(
    store: &Rc<MemoryJournalStore>,
    transaction: &Rc<FakeTransaction>,
    runner: &Rc<FakeRunner>,
    routes: &Rc<MemoryRoutes>,
    sources: &Rc<MemoryFieldSources>,
    clock: &Rc<AsOfClock>,
    flushes: &Rc<Cell<u32>>,
    wall: &Rc<Cell<i64>>,
    logs: &Rc<RefCell<Vec<String>>>,
) -> Replay {
    let (counter, wall, logs) = (flushes.clone(), wall.clone(), logs.clone());
    Replay::new(ReplayPorts {
        store: store.clone(),
        transaction: transaction.clone(),
        runner: runner.clone(),
        routes: routes.clone(),
        sources: sources.clone(),
        clock: clock.clone(),
        wall_clock: Rc::new(move || wall.get()),
        differ: Rc::new(HordeSequenceDiffer),
        after_rollback: Rc::new(move || counter.set(counter.get() + 1)),
        log: Rc::new(move |line: &str| logs.borrow_mut().push(line.to_owned())),
    })
}

/// An entry calling `route` with `body`, made `ago_ms` before receipt (the client clock right).
pub fn entry(n: u32, route_name: &str, body: Value, ago_ms: i64) -> JournalEntry {
    JournalEntry {
        id: id(n),
        route: route(route_name),
        params: EntryParams {
            method: None,
            path: BTreeMap::new(),
            query: BTreeMap::new(),
            body,
        },
        created_at_ms: RECEIVED - ago_ms,
        client_now_ms: RECEIVED,
        base: None,
        review: ReviewMode::Conflicts,
    }
}

/// An entry editing note `note` with `body`, the client having last seen `base`.
pub fn note_entry(n: u32, note: u64, body: Value, base: Option<Value>) -> JournalEntry {
    let mut entry = entry(n, NOTE, body, 60_000);
    entry
        .params
        .path
        .insert("id".into(), Value::String(note.to_string()));
    entry.base = base.map(|fields| EntryBase {
        resource: format!("note:{note}"),
        fields: match fields {
            Value::Map(map) => map.into_iter().collect(),
            _ => panic!("base fields must be a map"),
        },
    });
    entry
}

/// `{title, content}`.
pub fn body(title: &str, content: &str) -> Value {
    Value::map([("title", s(title)), ("content", s(content))])
}

/// The `code` of a result's error.
pub fn code(result: &EntryResult) -> Option<String> {
    match result.error.as_ref()?.get("code")? {
        Value::String(code) => Some(code.clone()),
        _ => None,
    }
}

/// The `data.status` of a result's error.
pub fn error_status(result: &EntryResult) -> Option<i64> {
    match result.error.as_ref()?.get("data")?.get("status")? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}

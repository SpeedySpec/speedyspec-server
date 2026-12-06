//! The admin API's offline journal, as a domain over ports.
//!
//! - [`same_value`]: whether two stored values are the same, compared as WordPress stores them.
//! - [`merge_field`]: the three-way merge of one field (base, current, offline).
//! - [`merge_lines`]: the diff3 merge of a long-text field, line by line.
//! - [`merged_value`]: whether a merge folded other people's changes into the offline edit.
//! - [`as_of_ms`] and [`AsOfClock`]: skew correction, and the clock a replay runs under; [`system_ms`], the wall
//!   clock a replay stamps claims and records with.
//! - [`journal_registrar`]: the `journal` routes over a [`Replay`].
//! - [`Replay`]: applies a user's journal entries as of their time, merging field by field, holding conflicts for
//!   review, idempotent by entry id; [`MemoryFieldSources`] is the registry of the routes' field sources.

mod clock;
mod fields;
mod lines;
mod merge;
mod outcome;
mod replay;
mod review;
mod routes;
mod values;

pub use clock::{AsOfClock, AsOfGuard, WallClock, as_of_ms, system_ms};
pub use fields::MemoryFieldSources;
pub use lines::{LineMerge, merge_lines};
pub use merge::{merge_field, merged_value};
pub use replay::{ErrorLog, Replay, ReplayPorts, Resolution, ResolveError};
pub use routes::{ReplayFactory, journal_registrar};
pub use values::same_value;

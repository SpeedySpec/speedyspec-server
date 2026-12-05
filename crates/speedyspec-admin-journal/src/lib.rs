//! The admin API's offline journal, as a domain over ports.
//!
//! - [`same_value`]: whether two stored values are the same, compared as WordPress stores them.
//! - [`merge_field`]: the three-way merge of one field (base, current, offline).
//! - [`merge_lines`]: the diff3 merge of a long-text field, line by line.
//! - [`merged_value`]: whether a merge folded other people's changes into the offline edit.
//! - [`as_of_ms`] and [`AsOfClock`]: skew correction, and the clock a replay runs under.

mod clock;
mod lines;
mod merge;
mod values;

pub use clock::{AsOfClock, AsOfGuard, as_of_ms};
pub use lines::{LineMerge, merge_lines};
pub use merge::{merge_field, merged_value};
pub use values::same_value;

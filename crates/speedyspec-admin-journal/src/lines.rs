//! The diff3 merge of long text.
//!
//! Both edit scripts (base → current, base → offline) are reduced to their changes, each a range of base lines and
//! the lines that replace it. The changes are walked in base order and grouped into hunks wherever they overlap; a
//! hunk takes the one side that changed it, or the shared text when both sides made the same change, and conflicts
//! otherwise.

use std::ops::Range;

use speedyspec_admin_journal_contracts::LineHunk;
use speedyspec_wp_text_diff::split_lines;
use speedyspec_wp_text_diff_contracts::{DiffOp, SequenceDiffer};

/// The outcome of a line merge.
#[derive(Clone, Debug, PartialEq)]
pub struct LineMerge {
    /// The merged text, when no hunk conflicts.
    pub merged: Option<String>,
    /// The changed regions, in base order; unchanged runs are left out.
    pub hunks: Vec<LineHunk>,
}

/// Which version a change belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Current,
    Offline,
}

/// One side's change: the base lines it replaces and the lines it puts there.
struct Change {
    side: Side,
    base: Range<usize>,
    lines: Range<usize>,
}

/// Merges `current` and `offline`, two edits of `base`, line by line (diff3).
///
/// Lines are split at `\n` as `explode( "\n", … )` splits them, so a `\r` stays at the end of its line and a final
/// newline survives as a trailing empty line. `differ` computes both edit scripts (Strategy). Changes whose base
/// ranges overlap are grouped into one hunk; an insertion overlaps a change it touches at either end, and two
/// insertions overlap at the same base line. A hunk only one side changed takes that side; one both sides changed
/// identically takes it once; one both changed differently conflicts. `merged` is `None` when any hunk conflicts.
pub fn merge_lines(
    base: &str,
    current: &str,
    offline: &str,
    differ: &dyn SequenceDiffer,
) -> LineMerge {
    let base = split_lines(base.as_bytes());
    let current = split_lines(current.as_bytes());
    let offline = split_lines(offline.as_bytes());

    let mut changes = changes_of(Side::Current, &differ.diff(&base, &current));
    changes.extend(changes_of(Side::Offline, &differ.diff(&base, &offline)));
    changes.sort_by_key(|change| (change.base.start, change.base.end));

    let side_lines = |side: Side| match side {
        Side::Current => &current,
        Side::Offline => &offline,
    };

    let mut hunks = Vec::new();
    let mut merged: Option<Vec<&[u8]>> = Some(Vec::new());
    let mut copied = 0;
    let mut next = 0;
    while next < changes.len() {
        let mut span = changes[next].base.clone();
        let mut end = next + 1;
        while end < changes.len() && overlaps(&span, &changes[end].base) {
            span.end = span.end.max(changes[end].base.end);
            end += 1;
        }
        let group = &changes[next..end];
        next = end;

        let current_lines = side_text(
            &base,
            &span,
            group,
            Side::Current,
            side_lines(Side::Current),
        );
        let offline_lines = side_text(
            &base,
            &span,
            group,
            Side::Offline,
            side_lines(Side::Offline),
        );
        let changed_current = group.iter().any(|change| change.side == Side::Current);
        let changed_offline = group.iter().any(|change| change.side == Side::Offline);
        let resolved = match (changed_current, changed_offline) {
            (true, false) => Some(&current_lines),
            (false, true) => Some(&offline_lines),
            _ if current_lines == offline_lines => Some(&current_lines),
            _ => None,
        };

        if let Some(out) = merged.as_mut() {
            out.extend_from_slice(&base[copied..span.start]);
            match resolved {
                Some(lines) => out.extend_from_slice(lines),
                None => merged = None,
            }
        }
        copied = span.end;

        hunks.push(LineHunk {
            base_start: span.start,
            base: strings(&base[span.clone()]),
            current: strings(&current_lines),
            offline: strings(&offline_lines),
            merged: resolved.map(|lines| strings(lines)),
            conflict: resolved.is_none(),
        });
    }

    let merged = merged.map(|mut out| {
        out.extend_from_slice(&base[copied..]);
        text(&out)
    });
    LineMerge { merged, hunks }
}

/// One side's changes from its edit script.
///
/// Consecutive non-copy operations fold into one change, so a replacement a differ reports as a delete and an add
/// (in either order) is the same change as one it reports as `Change`: otherwise the add's empty range could touch
/// the other side's change and conflict falsely.
fn changes_of(side: Side, ops: &[DiffOp]) -> Vec<Change> {
    let mut changes: Vec<Change> = Vec::new();
    let (mut at_base, mut at_lines) = (0, 0);
    let mut after_change = false;
    for op in ops {
        let (base, lines) = match op {
            DiffOp::Copy { orig, fin } => {
                at_base = orig.end;
                at_lines = fin.end;
                after_change = false;
                continue;
            }
            DiffOp::Delete { orig } => (orig.clone(), at_lines..at_lines),
            DiffOp::Add { fin } => (at_base..at_base, fin.clone()),
            DiffOp::Change { orig, fin } => (orig.clone(), fin.clone()),
        };
        at_base = base.end;
        at_lines = lines.end;
        match changes.last_mut() {
            Some(last) if after_change => {
                last.base.end = base.end;
                last.lines.end = lines.end;
            }
            _ => changes.push(Change { side, base, lines }),
        }
        after_change = true;
    }
    changes
}

/// Whether a change over `next` belongs to the hunk spanning `span`. Ranges of lines overlap when they share a
/// line; an empty range (an insertion) overlaps a range it touches at either end, or another insertion at the same
/// line.
fn overlaps(span: &Range<usize>, next: &Range<usize>) -> bool {
    if span.is_empty() || next.is_empty() {
        next.start <= span.end && span.start <= next.end
    } else {
        next.start < span.end && span.start < next.end
    }
}

/// What `side` made of the base lines in `span`: its changes in the group applied over the base lines.
fn side_text<'a>(
    base: &[&'a [u8]],
    span: &Range<usize>,
    group: &[Change],
    side: Side,
    lines: &[&'a [u8]],
) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut at = span.start;
    for change in group.iter().filter(|change| change.side == side) {
        out.extend_from_slice(&base[at..change.base.start]);
        out.extend_from_slice(&lines[change.lines.clone()]);
        at = change.base.end;
    }
    out.extend_from_slice(&base[at..span.end]);
    out
}

/// Lines as strings. The input was UTF-8 split at `\n`, so each line is still UTF-8 and nothing is lost.
fn strings(lines: &[&[u8]]) -> Vec<String> {
    lines
        .iter()
        .map(|line| String::from_utf8_lossy(line).into_owned())
        .collect()
}

/// Lines joined back with `\n`, as `implode( "\n", … )` joins them.
fn text(lines: &[&[u8]]) -> String {
    String::from_utf8_lossy(&lines.join(&b'\n')).into_owned()
}

//! The diff3 line merge.

use speedyspec_admin_journal::merge_lines;
use speedyspec_wp_text_diff::HordeSequenceDiffer;
use speedyspec_wp_text_diff_contracts::{DiffOp, SequenceDiffer};

fn lines(items: &[&str]) -> Vec<String> {
    items.iter().map(|line| (*line).to_string()).collect()
}

#[test]
fn identical_changes_merge_once() {
    let merge = merge_lines("a\nb\nc", "a\nB\nc", "a\nB\nc", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("a\nB\nc"));
    assert_eq!(merge.hunks.len(), 1);
    assert!(!merge.hunks[0].conflict);
    assert_eq!(merge.hunks[0].merged, Some(lines(&["B"])));
}

#[test]
fn insertions_same_place_conflict() {
    let merge = merge_lines("a\nb", "a\nX\nb", "a\nY\nb", &HordeSequenceDiffer);
    assert_eq!(merge.merged, None);
    assert_eq!(merge.hunks.len(), 1);
    let hunk = &merge.hunks[0];
    assert!(hunk.conflict);
    assert_eq!(hunk.base_start, 1);
    assert!(hunk.base.is_empty());
    assert_eq!(hunk.current, lines(&["X"]));
    assert_eq!(hunk.offline, lines(&["Y"]));
    assert_eq!(hunk.merged, None);
}

#[test]
fn insertions_same_place_identical_merge() {
    let merge = merge_lines("a\nb", "a\nX\nb", "a\nX\nb", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("a\nX\nb"));
    assert_eq!(merge.hunks.len(), 1);
    assert!(!merge.hunks[0].conflict);
}

#[test]
fn delete_vs_edit_conflicts() {
    let merge = merge_lines("a\nb\nc", "a\nc", "a\nB\nc", &HordeSequenceDiffer);
    assert_eq!(merge.merged, None);
    assert_eq!(merge.hunks.len(), 1);
    let hunk = &merge.hunks[0];
    assert!(hunk.conflict);
    assert_eq!(hunk.base, lines(&["b"]));
    assert!(hunk.current.is_empty());
    assert_eq!(hunk.offline, lines(&["B"]));
}

#[test]
fn trailing_newline_kept() {
    let merge = merge_lines("a\nb\n", "A\nb\n", "a\nb\n", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("A\nb\n"));
    let merge = merge_lines("a\nb", "a\nb\n", "A\nb", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("A\nb\n"));
}

#[test]
fn hunk_base_start_is_zero_based() {
    let merge = merge_lines(
        "a\nb\nc\nd",
        "a\nb\nc\nD",
        "a\nb\nc\nd",
        &HordeSequenceDiffer,
    );
    assert_eq!(merge.hunks.len(), 1);
    assert_eq!(merge.hunks[0].base_start, 3);
    let merge = merge_lines("a\nb", "A\nb", "a\nb", &HordeSequenceDiffer);
    assert_eq!(merge.hunks[0].base_start, 0);
}

#[test]
fn crlf_lines_preserved() {
    let merge = merge_lines(
        "a\r\nb\r\nc\r\n",
        "A\r\nb\r\nc\r\n",
        "a\r\nb\r\nC\r\n",
        &HordeSequenceDiffer,
    );
    assert_eq!(merge.merged.as_deref(), Some("A\r\nb\r\nC\r\n"));
    assert_eq!(merge.hunks[0].current, lines(&["A\r"]));
}

#[test]
fn unchanged_runs_are_not_hunks() {
    let merge = merge_lines("a\nb", "a\nb", "a\nb", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("a\nb"));
    assert!(merge.hunks.is_empty());
}

#[test]
fn adjacent_changes_on_different_sides_merge() {
    let merge = merge_lines(
        "a\nb\nc\nd",
        "A\nb\nc\nd",
        "a\nB\nc\nd",
        &HordeSequenceDiffer,
    );
    assert_eq!(merge.merged.as_deref(), Some("A\nB\nc\nd"));
    assert_eq!(merge.hunks.len(), 2);
    assert_eq!(merge.hunks[0].base_start, 0);
    assert_eq!(merge.hunks[1].base_start, 1);
    assert!(merge.hunks.iter().all(|hunk| !hunk.conflict));
}

#[test]
fn overlapping_changes_group_into_one_hunk() {
    // current changes lines 1-2, offline changes lines 2-3: one hunk over lines 1-3.
    let merge = merge_lines(
        "a\nb\nc\nd\ne",
        "a\nB\nC\nd\ne",
        "a\nb\nc2\nD\ne",
        &HordeSequenceDiffer,
    );
    assert_eq!(merge.merged, None);
    assert_eq!(merge.hunks.len(), 1);
    let hunk = &merge.hunks[0];
    assert_eq!(hunk.base_start, 1);
    assert_eq!(hunk.base, lines(&["b", "c", "d"]));
    assert_eq!(hunk.current, lines(&["B", "C", "d"]));
    assert_eq!(hunk.offline, lines(&["b", "c2", "D"]));
}

#[test]
fn changes_at_start_and_end() {
    let merge = merge_lines("a\nb\nc", "X\na\nb\nc", "a\nb\nc\nZ", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("X\na\nb\nc\nZ"));
    assert_eq!(merge.hunks.len(), 2);
    assert_eq!(merge.hunks[0].base_start, 0);
    assert_eq!(merge.hunks[1].base_start, 3);
}

#[test]
fn empty_base() {
    let merge = merge_lines("", "a", "", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("a"));
    let merge = merge_lines("", "a", "b", &HordeSequenceDiffer);
    assert_eq!(merge.merged, None);
    assert!(merge.hunks[0].conflict);
}

#[test]
fn insertion_next_to_other_sides_change_conflicts() {
    // An insertion touching the other side's changed lines has no single order: a conflict.
    let merge = merge_lines("a\nb\nc", "a\nB\nc", "a\nb\nX\nc", &HordeSequenceDiffer);
    assert_eq!(merge.merged, None);
    assert_eq!(merge.hunks.len(), 1);
    assert_eq!(merge.hunks[0].base_start, 1);
}

#[test]
fn utf8_round_trips() {
    let merge = merge_lines("é\nü\n", "É\nü\n", "é\nÜ\n", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("É\nÜ\n"));
}

/// A differ that reports each replacement as two operations, in the given order, as a differ other than Horde may.
struct SplitDiffer {
    add_first: bool,
}

impl SequenceDiffer for SplitDiffer {
    fn diff(&self, orig: &[&[u8]], fin: &[&[u8]]) -> Vec<DiffOp> {
        HordeSequenceDiffer
            .diff(orig, fin)
            .into_iter()
            .flat_map(|op| match op {
                DiffOp::Change { orig, fin } => {
                    let delete = DiffOp::Delete { orig };
                    let add = DiffOp::Add { fin };
                    if self.add_first {
                        vec![add, delete]
                    } else {
                        vec![delete, add]
                    }
                }
                other => vec![other],
            })
            .collect()
    }
}

#[test]
fn split_replacements_merge_like_changes() {
    for add_first in [false, true] {
        let differ = SplitDiffer { add_first };
        let merge = merge_lines("a\nb\nc", "A\nb\nc", "a\nB\nc", &differ);
        assert_eq!(
            merge.merged.as_deref(),
            Some("A\nB\nc"),
            "add_first: {add_first}"
        );
        assert_eq!(merge.hunks.len(), 2);
        assert_eq!(merge.hunks[0].base, lines(&["a"]));
        assert_eq!(merge.hunks[0].current, lines(&["A"]));
        assert_eq!(merge.hunks[1].base_start, 1);
        assert!(merge.hunks.iter().all(|hunk| !hunk.conflict));
        let merge = merge_lines("a\nb\nc", "a\nX\nc", "a\nY\nc", &differ);
        assert_eq!(merge.merged, None);
        assert_eq!(merge.hunks.len(), 1);
        assert_eq!(merge.hunks[0].current, lines(&["X"]));
        assert_eq!(merge.hunks[0].offline, lines(&["Y"]));
    }
}

#[test]
fn delete_first_line_and_edit_last_line_merge() {
    let merge = merge_lines("a\nb\nc", "b\nc", "a\nb\nC", &HordeSequenceDiffer);
    assert_eq!(merge.merged.as_deref(), Some("b\nC"));
    assert_eq!(merge.hunks.len(), 2);
    assert_eq!(merge.hunks[0].base_start, 0);
    assert!(merge.hunks[0].current.is_empty());
    assert_eq!(merge.hunks[1].base_start, 2);
    assert!(merge.hunks.iter().all(|hunk| !hunk.conflict));
}

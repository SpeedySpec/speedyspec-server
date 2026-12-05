//! The three-way merge of one field.

use speedyspec_admin_journal_contracts::FieldDiff;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_text_diff_contracts::SequenceDiffer;

use crate::lines::merge_lines;
use crate::values::same_value;

/// Merges one field's offline edit with what it holds now, against the base the client last saw.
///
/// - `current` is (loosely) `base`: nobody else changed it, so the offline value wins.
/// - `current` is (loosely) `offline`: both made the same change, so the current value stays.
/// - `offline` is (loosely) `base`: the offline edit left the field alone, so the current value (someone else's
///   change) stays.
/// - Otherwise, a `long_text` field whose three values are all strings is merged line by line ([`merge_lines`]),
///   and conflicts only where the two sides changed the same lines differently; any other field conflicts, with no
///   merged value.
///
/// `differ` is the line differ the long-text merge uses (Strategy).
pub fn merge_field(
    name: &str,
    base: &Value,
    current: &Value,
    offline: &Value,
    long_text: bool,
    differ: &dyn SequenceDiffer,
) -> FieldDiff {
    let mut diff = FieldDiff {
        name: name.to_string(),
        base: base.clone(),
        current: current.clone(),
        offline: offline.clone(),
        merged: None,
        conflict: false,
        hunks: None,
    };
    if same_value(current, base) {
        diff.merged = Some(offline.clone());
        return diff;
    }
    if same_value(current, offline) || same_value(offline, base) {
        diff.merged = Some(current.clone());
        return diff;
    }
    match (long_text, base, current, offline) {
        (true, Value::String(base), Value::String(current), Value::String(offline)) => {
            let lines = merge_lines(base, current, offline, differ);
            diff.conflict = lines.merged.is_none();
            diff.merged = lines.merged.map(Value::String);
            diff.hunks = Some(lines.hunks);
        }
        _ => diff.conflict = true,
    }
    diff
}

/// Whether any field's merged value differs from its offline value: the merge folded other people's changes into
/// the offline edit (the entry's status is then `merged`). Conflicting fields, with no merged value, do not count.
pub fn merged_value(diffs: &[FieldDiff]) -> bool {
    diffs.iter().any(|diff| {
        diff.merged
            .as_ref()
            .is_some_and(|merged| !same_value(merged, &diff.offline))
    })
}

//! The field-level three-way merge and loose value comparison.

use speedyspec_admin_journal::{merge_field, merged_value, same_value};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_text_diff::HordeSequenceDiffer;

fn s(text: &str) -> Value {
    Value::from(text)
}

#[test]
fn untouched_by_others_takes_offline() {
    let diff = merge_field(
        "title",
        &s("a"),
        &s("a"),
        &s("b"),
        false,
        &HordeSequenceDiffer,
    );
    assert_eq!(diff.name, "title");
    assert_eq!(diff.merged, Some(s("b")));
    assert!(!diff.conflict);
    assert_eq!(diff.hunks, None);
    assert!(!merged_value(&[diff]));
}

#[test]
fn already_equal_noop() {
    let diff = merge_field(
        "title",
        &s("a"),
        &s("b"),
        &s("b"),
        false,
        &HordeSequenceDiffer,
    );
    assert_eq!(diff.merged, Some(s("b")));
    assert!(!diff.conflict);
    assert!(!merged_value(&[diff]));
}

#[test]
fn already_equal_loosely_keeps_current() {
    let diff = merge_field(
        "count",
        &s("0"),
        &s("1"),
        &Value::Int(1),
        false,
        &HordeSequenceDiffer,
    );
    assert_eq!(diff.merged, Some(s("1")));
    assert!(!diff.conflict);
    assert!(
        !merged_value(&[diff]),
        "a loose-equal merged value is not someone else's change"
    );
}

#[test]
fn both_changed_conflicts() {
    let diff = merge_field(
        "title",
        &s("a"),
        &s("b"),
        &s("c"),
        false,
        &HordeSequenceDiffer,
    );
    assert!(diff.conflict);
    assert_eq!(diff.merged, None);
    assert_eq!(diff.hunks, None);
    assert_eq!(diff.base, s("a"));
    assert_eq!(diff.current, s("b"));
    assert_eq!(diff.offline, s("c"));
    assert!(!merged_value(&[diff]));
}

#[test]
fn loose_scalars_equal() {
    assert!(same_value(&s("1"), &Value::Int(1)));
    assert!(same_value(&Value::Bool(true), &s("1")));
    assert!(same_value(&Value::Bool(false), &s("")));
    assert!(same_value(&Value::Null, &s("")));
    assert!(same_value(&Value::Float(1.5), &s("1.5")));
    assert!(!same_value(&s("01"), &Value::Int(1)));
    // PHP prints whole floats without a fraction, and with 14 significant digits.
    assert!(same_value(&Value::Float(1.0), &s("1")));
    assert!(same_value(&Value::Float(0.1 + 0.2), &s("0.3")));
    assert!(same_value(&Value::Float(1e15), &s("1.0E+15")));
    assert!(same_value(&Value::Float(-2.5e-7), &s("-2.5E-7")));
    assert!(same_value(&Value::Float(0.0001), &s("0.0001")));
    assert!(same_value(&Value::Int(-42), &s("-42")));
    assert!(!same_value(&Value::Bool(true), &s("true")));
    assert!(!same_value(&s("1"), &Value::List(vec![s("1")])));
}

#[test]
fn maps_compare_as_json() {
    let a = Value::map([("x", Value::Int(1)), ("y", Value::List(vec![s("a")]))]);
    let reordered = Value::map([("y", Value::List(vec![s("a")])), ("x", Value::Int(1))]);
    let stringy = Value::map([("x", s("1")), ("y", Value::List(vec![s("a")]))]);
    assert!(same_value(&a, &a.clone()));
    assert!(
        same_value(&a, &reordered),
        "JSON objects compare without regard to key order"
    );
    assert!(
        !same_value(&a, &stringy),
        "inside a map, 1 and \"1\" are different JSON"
    );
    assert!(!same_value(
        &Value::List(vec![s("a"), s("b")]),
        &Value::List(vec![s("b"), s("a")])
    ));
    assert!(!same_value(
        &Value::List(vec![]),
        &Value::map(Vec::<(String, Value)>::new())
    ));
}

#[test]
fn long_text_disjoint_lines_merge() {
    let diff = merge_field(
        "content",
        &s("a\nb\nc\n"),
        &s("A\nb\nc\n"),
        &s("a\nb\nC\n"),
        true,
        &HordeSequenceDiffer,
    );
    assert!(!diff.conflict);
    assert_eq!(diff.merged, Some(s("A\nb\nC\n")));
    let hunks = diff.hunks.clone().expect("long text reports hunks");
    assert_eq!(hunks.len(), 2);
    assert!(hunks.iter().all(|hunk| !hunk.conflict));
    assert!(merged_value(&[diff]));
}

#[test]
fn long_text_same_line_conflicts() {
    let diff = merge_field(
        "content",
        &s("a\nb\nc\n"),
        &s("a\nX\nc\n"),
        &s("a\nY\nc\n"),
        true,
        &HordeSequenceDiffer,
    );
    assert!(diff.conflict);
    assert_eq!(diff.merged, None);
    let hunks = diff.hunks.expect("long text reports hunks");
    assert_eq!(hunks.len(), 1);
    assert!(hunks[0].conflict);
    assert_eq!(hunks[0].base_start, 1);
    assert_eq!(hunks[0].base, vec!["b".to_string()]);
    assert_eq!(hunks[0].current, vec!["X".to_string()]);
    assert_eq!(hunks[0].offline, vec!["Y".to_string()]);
    assert_eq!(hunks[0].merged, None);
}

#[test]
fn long_text_off_for_short_fields() {
    let diff = merge_field(
        "content",
        &s("a\nb\nc\n"),
        &s("A\nb\nc\n"),
        &s("a\nb\nC\n"),
        false,
        &HordeSequenceDiffer,
    );
    assert!(diff.conflict);
    assert_eq!(diff.merged, None);
    assert_eq!(diff.hunks, None);
}

#[test]
fn long_text_needs_three_strings() {
    let diff = merge_field(
        "content",
        &Value::Null,
        &s("a\n"),
        &s("b\n"),
        true,
        &HordeSequenceDiffer,
    );
    assert!(diff.conflict);
    assert_eq!(diff.merged, None);
    assert_eq!(diff.hunks, None);
}

#[test]
fn merged_value_ignores_conflicts_and_spots_folded_changes() {
    let plain = merge_field("a", &s("1"), &s("1"), &s("2"), false, &HordeSequenceDiffer);
    let conflict = merge_field("b", &s("1"), &s("2"), &s("3"), false, &HordeSequenceDiffer);
    assert!(!merged_value(&[plain.clone(), conflict]));
    assert!(!merged_value(&[]));
    let folded = merge_field(
        "c",
        &s("x\ny"),
        &s("X\ny"),
        &s("x\nY"),
        true,
        &HordeSequenceDiffer,
    );
    assert!(merged_value(&[plain, folded]));
}

#[test]
fn untouched_offline_takes_current() {
    // The offline edit left the field as the client saw it; someone else changed it meanwhile.
    let diff = merge_field(
        "title",
        &s("a"),
        &s("b"),
        &s("a"),
        false,
        &HordeSequenceDiffer,
    );
    assert_eq!(diff.merged, Some(s("b")));
    assert!(!diff.conflict);
    assert!(merged_value(&[diff]));
}

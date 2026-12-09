//! What the classic controls show over a stored value (ruling P7): a select's shown choice and the checkboxes that
//! cannot show theirs.

mod support;

use speedyspec_admin_settings::{ShownChoice, shown_choice, unshown_checkboxes};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use support::{World, map, s};

fn choices(values: &[Value]) -> Vec<Value> {
    values
        .iter()
        .map(|v| map(&[("value", v.clone()), ("label", s("Label"))]))
        .collect()
}

#[test]
fn shown_choice_first_choice_when_missing() {
    let roles = choices(&[s("subscriber"), s("editor")]);
    assert_eq!(
        shown_choice(&s("ghost"), &roles, None),
        ShownChoice {
            value: s("subscriber"),
            unshown: true
        }
    );
    assert_eq!(
        shown_choice(&s("editor"), &roles, None),
        ShownChoice {
            value: s("editor"),
            unshown: false
        }
    );

    // Compared as strings: a stored "1" is the choice 1, and keeps its own type.
    let weekdays = choices(&[Value::Int(0), Value::Int(1)]);
    assert_eq!(
        shown_choice(&s("1"), &weekdays, None),
        ShownChoice {
            value: s("1"),
            unshown: false
        }
    );
    assert_eq!(
        shown_choice(&Value::Int(9), &weekdays, None),
        ShownChoice {
            value: Value::Int(0),
            unshown: true
        }
    );
    // The first choice whose string is the stored one's: unshown only when the strings differ.
    assert_eq!(
        shown_choice(&Value::Bool(false), &choices(&[s(""), s("x")]), None),
        ShownChoice {
            value: Value::Bool(false),
            unshown: false
        }
    );

    // No options: what a classic save stores for nothing, else the stored value.
    assert_eq!(
        shown_choice(&s("ghost"), &[], Some(s(""))),
        ShownChoice {
            value: s(""),
            unshown: true
        }
    );
    assert_eq!(
        shown_choice(&s("ghost"), &[], None),
        ShownChoice {
            value: s("ghost"),
            unshown: false
        }
    );
}

#[test]
fn unshown_checkbox_values() {
    let world = World::new();
    {
        let mut options = world.options.borrow_mut();
        options.insert("on".into(), HookValue::Str("1".into()));
        options.insert("off".into(), HookValue::Str(String::new()));
        options.insert("zero".into(), HookValue::Int(0));
        options.insert("yes".into(), HookValue::Str("yes".into()));
        options.insert("two".into(), HookValue::Int(2));
        options.insert("true".into(), HookValue::Bool(true));
        options.insert(
            "list".into(),
            HookValue::Array(vec![(Key::Int(0), HookValue::Str("1".into()))]),
        );
        options.insert("not_a_field".into(), HookValue::Str("yes".into()));
    }
    let names = [
        "on",
        "off",
        "zero",
        "missing",
        "yes",
        "two",
        "true",
        "list",
        "not_a_field",
    ];
    let fields = ["on", "off", "zero", "missing", "yes", "two", "true", "list"];
    assert_eq!(
        unshown_checkboxes(&world.ports(), &names, &fields),
        ["yes", "two", "list"]
    );
}

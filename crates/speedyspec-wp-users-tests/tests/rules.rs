//! The read rules' cases the recording reports only in part: `_get_non_cached_ids()`'s notices, the data mapper's
//! round trip with multisite and plugin columns, and the quirks Review Focus names.

mod support;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::{UserDataMapper, get_data_by, non_cached_ids, sanitize_user_field};
use speedyspec_wp_users_contracts::{Redacted, User, UserId};
use support::{Fixture, Rig, recording};

fn rig() -> (Rig, Fixture) {
    let (_, recorded) = recording(false);
    let fixture = Fixture::from_recording(&recorded);
    (Rig::new(&fixture, false), fixture)
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

#[test]
fn non_cached_ids_notices() {
    let (rig, _) = rig();
    let ids = PhpValue::Array(
        [
            s("16.3"),
            PhpValue::Float(16.3),
            PhpValue::Null,
            PhpValue::Int(2),
            s("2"),
            s("02"),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, v)| (PhpKey::Int(i as i64), v))
        .collect(),
    );
    let missing = non_cached_ids(&ids, "users", &rig.ports()).unwrap();
    assert_eq!(missing, vec![2]);
    let raised = rig.notices.0.borrow().clone();
    let given: Vec<&str> = raised
        .iter()
        .map(|(f, m, v)| {
            assert_eq!(f, "_get_non_cached_ids");
            assert_eq!(v, "6.3.0");
            m.as_str()
        })
        .collect();
    assert_eq!(
        given,
        [
            "Object ID must be an integer, string given.",
            "Object ID must be an integer, double given.",
            "Object ID must be an integer, NULL given.",
            "Object ID must be an integer, string given.",
        ]
    );
    assert!(non_cached_ids(&s("1,2"), "users", &rig.ports()).is_err());
}

#[test]
fn mapper_round_trip() {
    let user = User {
        id: UserId(9),
        login: b"ms".to_vec(),
        pass: Redacted::new(b"$generic$x".to_vec()),
        nicename: b"ms".to_vec(),
        email: b"ms@example.org".to_vec(),
        url: b"https://example.org".to_vec(),
        registered: b"0000-00-00 00:00:00".to_vec(),
        activation_key: Redacted::default(),
        status: 2,
        display_name: "M\u{e9} \u{1f600}".as_bytes().to_vec(),
        spam: Some(1),
        deleted: Some(0),
        extra: vec![
            (b"plugin_col".to_vec(), Some(b"x".to_vec())),
            (b"plugin_null".to_vec(), None),
        ],
    };
    let data = UserDataMapper::to_data(&user);
    let PhpValue::Object { class, properties } = &data else {
        panic!("not an object: {data:?}")
    };
    assert_eq!(class, "stdClass");
    assert_eq!(properties[0], (PhpKey::Str(b"ID".to_vec()), s("9")));
    assert_eq!(
        properties[8],
        (PhpKey::Str(b"user_status".to_vec()), s("2"))
    );
    assert_eq!(properties[10], (PhpKey::Str(b"spam".to_vec()), s("1")));
    assert_eq!(
        properties[13],
        (PhpKey::Str(b"plugin_null".to_vec()), PhpValue::Null)
    );
    assert_eq!(UserDataMapper::from_data(&data), Some(user));
    assert_eq!(UserDataMapper::from_data(&s("x")), None);
}

/// Review Focus 2: the values `get_data_by()` refuses before any query, and the ones it reads.
#[test]
fn get_data_by_values() {
    let (rig, fixture) = rig();
    let ed = fixture.id("user:ed").unwrap();
    let ports = rig.ports();
    let by = |field: &str, value: PhpValue| get_data_by(&s(field), &value, &ports).unwrap();
    for value in [
        PhpValue::Bool(true),
        s("abc"),
        PhpValue::Int(0),
        PhpValue::Int(-1),
        s("0x1A"),
    ] {
        assert!(by("id", value.clone()).is_none(), "{value:?}");
    }
    assert!(by("Id", PhpValue::Int(ed)).is_none());
    for value in [format!(" {ed}"), format!("{ed} "), format!("{ed}.9")] {
        assert!(by("ID", s(&value)).is_some(), "{value}");
    }
    assert!(by("login", s("0")).is_none());
    assert!(by("login", s(" ")).is_none());
    assert!(by("login", s(" ed ")).is_some());
    let thrown = get_data_by(&s("login"), &PhpValue::Array(vec![]), &ports);
    assert!(
        matches!(&thrown, Err(speedyspec_wp_users_contracts::UserError::Type(m)) if m.contains("array given")),
        "{thrown:?}"
    );
}

/// `sanitize_user_field()`'s quirks: `wp_user_level` counts as prefixed, `ID` stays an int, a non-scalar skips the
/// filters.
#[test]
fn sanitize_field_quirks() {
    let (rig, _) = rig();
    let ports = rig.ports();
    let run = |field: &str, value: HookValue, context: &str| {
        sanitize_user_field(&s(field), value, &PhpValue::Int(1), &s(context), &ports).unwrap()
    };
    assert_eq!(
        run("ID", HookValue::Str("5abc".into()), "attribute"),
        HookValue::Int(5)
    );
    let list = HookValue::Array(vec![]);
    assert_eq!(run("first_name", list.clone(), "display"), list);
    assert_eq!(
        run("first_name", HookValue::Bool(true), "display"),
        HookValue::Bool(true)
    );
    assert_eq!(
        run("wp_user_level", HookValue::Str("7".into()), "attribute"),
        HookValue::Str("7".into())
    );
}

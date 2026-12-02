//! `WP_Roles`' rules as pure steps on the state, and the option store's conformance.

mod support;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users::{
    OptionRoleStore, RoleWrite, add_cap, add_role, finish_add_role, normalize_capabilities,
    remove_cap, remove_role, role_entries, role_key, role_names,
};
use speedyspec_wp_users_contracts::RolesState;
use speedyspec_wp_users_contracts::conformance::role_store_suite;
use support::{FakeSites, MapOptions, arr, list, s};

fn editor_state() -> RolesState {
    RolesState {
        roles: arr(vec![(
            "editor",
            arr(vec![
                ("name", s("Editor")),
                (
                    "capabilities",
                    arr(vec![("edit_posts", PhpValue::Bool(true))]),
                ),
            ]),
        )]),
        role_names: arr(vec![("editor", s("Editor"))]),
        role_objects: arr(vec![("editor", PhpValue::Bool(true))]),
        ..RolesState::default()
    }
}

#[test]
fn add_role_refuses_empty_and_existing() {
    for role in [
        s(""),
        s("0"),
        PhpValue::Null,
        PhpValue::Bool(false),
        s("editor"),
    ] {
        let mut state = editor_state();
        let before = state.clone();
        let (caps, write) = add_role(&mut state, &role, &s("Name"), &PhpValue::Array(vec![]));
        assert_eq!(caps, None, "{role:?}");
        assert_eq!(write, RoleWrite::None);
        assert_eq!(state, before);
    }
}

#[test]
fn add_role_fills_numeric_capabilities() {
    let filled = arr(vec![
        ("read", PhpValue::Bool(true)),
        ("edit_posts", PhpValue::Bool(true)),
    ]);
    assert_eq!(
        normalize_capabilities(&list(vec![s("read"), s("edit_posts")])),
        filled
    );
    assert_eq!(
        normalize_capabilities(&PhpValue::Array(vec![(PhpKey::Int(1), s("read"))])),
        arr(vec![("read", PhpValue::Bool(true))])
    );
    let keyed = arr(vec![("read", PhpValue::Bool(true))]);
    assert_eq!(normalize_capabilities(&keyed), keyed);
    let mixed = PhpValue::Array(vec![
        (PhpKey::Int(0), s("read")),
        (PhpKey::Str(b"x".to_vec()), PhpValue::Bool(true)),
    ]);
    assert_eq!(normalize_capabilities(&mixed), mixed);

    let mut state = editor_state();
    let (caps, write) = add_role(&mut state, &s("shop"), &s("Shop"), &list(vec![s("read")]));
    assert_eq!(caps, Some(arr(vec![("read", PhpValue::Bool(true))])));
    assert_eq!(
        write,
        RoleWrite::Save {
            autoload: Some(true)
        }
    );
    finish_add_role(&mut state, &s("shop"), &s("Shop"));
    assert_eq!(
        role_names(&state.roles),
        vec![
            (PhpKey::Str(b"editor".to_vec()), s("Editor")),
            (PhpKey::Str(b"shop".to_vec()), s("Shop"))
        ]
    );
    assert_eq!(support::at(&state.role_names, "shop"), &s("Shop"));
}

#[test]
fn add_role_without_db_writes_nothing() {
    let mut state = RolesState {
        use_db: PhpValue::Bool(false),
        ..editor_state()
    };
    let (caps, write) = add_role(&mut state, &s("shop"), &s("Shop"), &PhpValue::Array(vec![]));
    assert!(caps.is_some());
    assert_eq!(write, RoleWrite::None);
}

#[test]
fn numeric_role_names_are_int_keys() {
    let mut state = editor_state();
    add_role(
        &mut state,
        &s("123"),
        &s("Numeric"),
        &PhpValue::Array(vec![]),
    );
    let PhpValue::Array(roles) = &state.roles else {
        panic!()
    };
    assert_eq!(roles[1].0, PhpKey::Int(123));
}

#[test]
fn remove_role_drops_all_three() {
    let mut state = editor_state();
    assert_eq!(
        remove_role(&mut state, &s("editor")),
        (true, RoleWrite::Save { autoload: None })
    );
    assert_eq!(state.roles, PhpValue::Array(vec![]));
    assert_eq!(state.role_names, PhpValue::Array(vec![]));
    assert_eq!(state.role_objects, PhpValue::Array(vec![]));
    // Keyed on role_objects, as WordPress checks it.
    let mut state = RolesState {
        role_objects: PhpValue::Array(vec![]),
        ..editor_state()
    };
    assert_eq!(
        remove_role(&mut state, &s("editor")),
        (false, RoleWrite::None)
    );
}

#[test]
fn add_cap_unknown_role_is_noop() {
    let mut state = editor_state();
    assert_eq!(
        add_cap(&mut state, &s("nobody"), &s("x"), &PhpValue::Bool(true)),
        RoleWrite::None
    );
    assert_eq!(state, editor_state());
    assert_eq!(
        add_cap(&mut state, &s("editor"), &s("x"), &s("yes")),
        RoleWrite::Save { autoload: None }
    );
    let caps = support::at(support::at(&state.roles, "editor"), "capabilities");
    assert_eq!(support::at(caps, "x"), &s("yes"));
}

#[test]
fn remove_cap_unsets_nested() {
    let mut state = editor_state();
    assert_eq!(
        remove_cap(&mut state, &s("editor"), &s("edit_posts")),
        RoleWrite::Save { autoload: None }
    );
    assert_eq!(
        support::at(support::at(&state.roles, "editor"), "capabilities"),
        &PhpValue::Array(vec![])
    );
    assert_eq!(
        remove_cap(&mut state, &s("editor"), &s("missing")),
        RoleWrite::Save { autoload: None }
    );
    assert_eq!(
        remove_cap(&mut state, &s("nobody"), &s("read")),
        RoleWrite::None
    );
}

#[test]
fn init_roles_empty_is_none() {
    assert!(role_entries(&PhpValue::Null).is_empty());
    assert!(role_entries(&PhpValue::Array(vec![])).is_empty());
    let state = editor_state();
    assert_eq!(
        role_entries(&state.roles),
        vec![(
            PhpKey::Str(b"editor".to_vec()),
            arr(vec![("edit_posts", PhpValue::Bool(true))])
        )]
    );
}

#[test]
fn role_key_appends_user_roles() {
    assert_eq!(role_key(b"wp_2_"), b"wp_2_user_roles".to_vec());
}

#[test]
fn option_store_conformance() {
    role_store_suite(&|| {
        let options = Box::leak(Box::new(MapOptions::default()));
        let sites = Box::leak(Box::new(FakeSites {
            multisite: true,
            ..FakeSites::default()
        }));
        Box::new(OptionRoleStore::new(options, sites))
    });
}

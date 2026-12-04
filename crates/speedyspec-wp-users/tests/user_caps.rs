//! `WP_User`'s role and capability steps, the level reduction and site membership's pure steps (class-wp-user.php
//! L509-L760, user.php L1060-L1221, ms-functions.php L266-L276).

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users::{
    SetRoleActions, add_role_change, capability_site_ids, is_spammy, level_reduction, member_key,
    new_primary, remove_cap_change, role_caps, set_role_actions, set_role_start, single_site_blogs,
    valid_site_id,
};
use speedyspec_wp_users_contracts::{UserError, UserState};

fn s(t: &str) -> PhpValue {
    PhpValue::Str(t.as_bytes().to_vec())
}

fn k(t: &str) -> PhpKey {
    PhpKey::Str(t.as_bytes().to_vec())
}

fn map(entries: &[(&str, PhpValue)]) -> PhpValue {
    PhpValue::Array(entries.iter().map(|(n, v)| (k(n), v.clone())).collect())
}

fn list(values: &[&str]) -> PhpValue {
    PhpValue::Array(
        values
            .iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), s(v)))
            .collect(),
    )
}

fn roles(
    state: &mut UserState,
    known: &[&str],
    with: &[(&str, PhpValue)],
) -> Result<PhpValue, UserError> {
    let defined: Vec<(String, PhpValue)> = with
        .iter()
        .map(|(n, v)| (n.to_string(), v.clone()))
        .collect();
    let known: Vec<String> = known.iter().map(|n| n.to_string()).collect();
    role_caps(
        state,
        &mut |key| {
            Ok(matches!(key, PhpKey::Str(b) if known.iter().any(|n| n.as_bytes() == b.as_slice())))
        },
        &mut |role| {
            Ok(defined
                .iter()
                .find(|(n, _)| s(n) == *role)
                .map(|(_, caps)| caps.clone()))
        },
    )
}

#[test]
fn role_caps_rules() {
    let t = PhpValue::Bool(true);
    let editor = map(&[("edit_posts", t.clone()), ("edit_others_posts", t.clone())]);
    let mut state = UserState {
        caps: map(&[
            ("editor", t.clone()),
            ("edit_others_posts", PhpValue::Bool(false)),
        ]),
        ..UserState::default()
    };
    let all = roles(&mut state, &["editor"], &[("editor", editor.clone())]).unwrap();
    assert_eq!(state.roles, list(&["editor"]));
    // The user's caps override the role's (array_merge), then the role names stay in allcaps.
    assert_eq!(
        all,
        map(&[
            ("edit_posts", t.clone()),
            ("edit_others_posts", PhpValue::Bool(false)),
            ("editor", t.clone()),
        ])
    );
    // A string caps keeps the old roles.
    let mut state = UserState {
        caps: s("garbage"),
        roles: list(&["editor"]),
        ..UserState::default()
    };
    roles(&mut state, &["editor"], &[("editor", editor)]).unwrap();
    assert_eq!(state.roles, list(&["editor"]));
    // A role is_role() names whose object is gone adds nothing.
    let mut state = UserState {
        caps: map(&[("ghost", t.clone())]),
        ..UserState::default()
    };
    let all = roles(&mut state, &["ghost"], &[]).unwrap();
    assert_eq!(all, map(&[("ghost", t)]));
}

#[test]
fn set_role_order() {
    let t = PhpValue::Bool(true);
    let mut state = UserState {
        caps: map(&[("editor", t.clone()), ("author", t.clone())]),
        roles: list(&["editor", "author"]),
        ..UserState::default()
    };
    let old = set_role_start(&mut state, &s("author")).unwrap();
    assert_eq!(state.caps, map(&[("author", t.clone())]));
    assert_eq!(state.roles, map(&[("author", t.clone())]));
    assert_eq!(
        set_role_actions(&old, &s("author")),
        SetRoleActions {
            removed: vec![s("editor")],
            added: false
        }
    );
    let mut state = UserState {
        caps: map(&[("editor", t.clone()), ("x", t.clone())]),
        roles: list(&["editor"]),
        ..UserState::default()
    };
    assert_eq!(set_role_start(&mut state.clone(), &s("editor")), None);
    let old = set_role_start(&mut state, &s("")).unwrap();
    assert_eq!(state.caps, map(&[("x", t.clone())]));
    assert_eq!(state.roles, PhpValue::Array(vec![]));
    assert_eq!(
        set_role_actions(&old, &s("")),
        SetRoleActions {
            removed: vec![s("editor")],
            added: false
        }
    );
    let mut state = UserState {
        roles: list(&["author"]),
        ..UserState::default()
    };
    assert!(!add_role_change(&mut state, &s("author")));
    assert!(!add_role_change(&mut state, &s("")));
    assert!(add_role_change(&mut state, &s("editor")));
    assert!(!remove_cap_change(&mut state, &s("missing")));
}

#[test]
fn levels() {
    let zero = PhpValue::Int(0);
    assert_eq!(level_reduction(&zero, &s("level_10")), PhpValue::Int(10));
    assert_eq!(level_reduction(&zero, &s("LEVEL_3")), PhpValue::Int(3));
    assert_eq!(level_reduction(&zero, &s("level_11")), zero);
    assert_eq!(level_reduction(&zero, &s("level_3\n")), PhpValue::Int(3));
    assert_eq!(
        level_reduction(&PhpValue::Int(5), &s("level_3")),
        PhpValue::Int(5)
    );
    assert_eq!(level_reduction(&zero, &PhpValue::Int(7)), zero);
    assert_eq!(level_reduction(&s("x"), &s("level_2")), s("x"));
}

/// Review Focus 5's pure parts.
#[test]
fn membership_rules() {
    let keys: Vec<PhpKey> = [
        "wp_capabilities",
        "wp_2_capabilities",
        "wp_3_user_level",
        "other_4_capabilities",
        "wp_x_capabilities",
        "wp_ 5_capabilities",
    ]
    .iter()
    .map(|n| k(n))
    .collect();
    assert_eq!(capability_site_ids(&keys, b"wp_", true), vec![1, 2, 5]);
    assert_eq!(capability_site_ids(&keys, b"wp_", false), vec![2, 5]);
    assert_eq!(member_key(b"wp_", &PhpValue::Int(1)), b"wp_capabilities");
    assert_eq!(member_key(b"wp_", &s("1")), b"wp_1_capabilities");
    assert_eq!(member_key(b"wp_", &PhpValue::Int(2)), b"wp_2_capabilities");
    assert!(valid_site_id(&s("2")) && !valid_site_id(&s("x")) && !valid_site_id(&PhpValue::Int(0)));
    assert!(!valid_site_id(&PhpValue::Int(-1)) && valid_site_id(&PhpValue::Float(1.5)));
    assert!(is_spammy(Some(&s("1"))) && !is_spammy(Some(&PhpValue::Int(1))) && !is_spammy(None));
    let blogs = single_site_blogs(1, s("Site"), s("http://example.org"));
    assert_eq!(new_primary(&blogs, 1), (s(""), s("")));
    let PhpValue::Array(items) = &blogs else {
        unreachable!()
    };
    assert_eq!(items[0].0, PhpKey::Int(1));
    assert_eq!(new_primary(&blogs, 2), (PhpValue::Int(1), s("")));
}

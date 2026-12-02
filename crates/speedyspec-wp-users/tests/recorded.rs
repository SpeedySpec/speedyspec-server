//! Replays the recorded role steps of `compat/users-capabilities` through the Rust rules: each step with no hook
//! context, from the state the step before it recorded, must leave `roles` and `role_names` as WordPress did and
//! write the option exactly when WordPress did.

mod support;

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users::{RoleWrite, add_cap, add_role, finish_add_role, remove_cap, remove_role};
use speedyspec_wp_users_contracts::RolesState;
use support::{at, from_arg, from_recorded, steps};

/// The state a `compat_caps_roles` report recorded: `$wp_roles`' properties (objects as class and properties) and the
/// stored option.
fn recorded_state(returned: &PhpValue) -> Option<(RolesState, PhpValue)> {
    let state = at(returned, "state");
    let vars = at(state, "vars");
    if !matches!(vars, PhpValue::Array(_)) {
        return None;
    }
    let roles = RolesState {
        roles: at(vars, "roles").clone(),
        role_objects: at(vars, "role_objects").clone(),
        role_names: at(vars, "role_names").clone(),
        role_key: at(vars, "role_key").clone(),
        use_db: at(vars, "use_db").clone(),
        site_id: at(vars, "site_id").clone(),
        dynamic: Vec::new(),
    };
    Some((roles, at(state, "stored").clone()))
}

#[test]
fn role_rules_replay() {
    let all = steps();
    let mut replayed = 0;
    for (i, step) in all.iter().enumerate() {
        if step.call != "compat_caps_roles" || step.args.len() != 2 || i == 0 {
            continue;
        }
        let before_step = &all[i - 1];
        if before_step.scenario != step.scenario || before_step.call != "compat_caps_roles" {
            continue;
        }
        let Some((mut state, stored_before)) =
            recorded_state(&from_recorded(&before_step.returned))
        else {
            continue;
        };
        let after = from_recorded(&step.returned);
        let Some((want, stored_after)) = recorded_state(&after) else {
            continue;
        };
        let op = step.args[0].as_str().expect("an op");
        let args: Vec<PhpValue> = match from_arg(&step.args[1]) {
            PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
            _ => vec![],
        };
        let arg = |n: usize| args.get(n).cloned().unwrap_or(PhpValue::Null);
        let write = match op {
            "add_role" => {
                let caps = args.get(2).cloned().unwrap_or(PhpValue::Array(vec![]));
                let (made, write) = add_role(&mut state, &arg(0), &arg(1), &caps);
                if made.is_some() {
                    finish_add_role(&mut state, &arg(0), &arg(1));
                }
                write
            }
            "remove_role" => remove_role(&mut state, &arg(0)).1,
            "roles->add_cap" => add_cap(
                &mut state,
                &arg(0),
                &arg(1),
                &args.get(2).cloned().unwrap_or(PhpValue::Bool(true)),
            ),
            "roles->remove_cap" => remove_cap(&mut state, &arg(0), &arg(1)),
            _ => continue,
        };
        let at_step = format!("{} step {} ({op} {:?})", step.scenario, step.index, args);
        assert_eq!(state.roles, want.roles, "roles after {at_step}");
        assert_eq!(
            state.role_names, want.role_names,
            "role_names after {at_step}"
        );
        match write {
            RoleWrite::Save { .. } => {
                assert_eq!(state.roles, stored_after, "the write of {at_step}")
            }
            RoleWrite::None => assert_eq!(
                stored_before, stored_after,
                "no write expected at {at_step}"
            ),
        }
        replayed += 1;
    }
    assert!(replayed >= 20, "only {replayed} role steps replayed");
}

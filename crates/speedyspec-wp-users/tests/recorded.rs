//! Replays the recorded role steps of `compat/users-capabilities` through the Rust rules: each step with no hook
//! context, from the state the step before it recorded, must leave `roles` and `role_names` as WordPress did and
//! write the option exactly when WordPress did.

pub mod support;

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

mod caps {
    use std::rc::Rc;

    use serde_json::Value as Json;
    use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
    use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
    use speedyspec_wp_hooks_contracts::HookValue;
    use speedyspec_wp_hooks_memory::MemoryHookStore;
    use speedyspec_wp_users::{CapabilityPorts, MapMetaCap};

    use super::support::{World, at, from_arg, from_recorded, steps};

    /// The step's context keys the Rust replay can apply to the world; a step with any other (a callback, a block
    /// editor context, a global, a current user) is the php crate's to replay.
    const APPLIED: [&str; 3] = ["options", "site_options", "meta_caps"];

    fn ports<'a>(world: &'a World, hooks: &'a WpHookApi) -> CapabilityPorts<'a> {
        CapabilityPorts {
            hooks,
            options: &world.options,
            network: &world.network,
            posts: world,
            terms: world,
            comments: world,
            meta: world,
            file_mods: world,
            constants: world,
            sites: &world.sites,
            users: world,
            translator: world,
            notices: world,
            super_admins: None,
        }
    }

    /// The notices a step's log recorded, in order.
    fn recorded_notices(log: &PhpValue) -> Vec<PhpValue> {
        match log {
            PhpValue::Array(items) => items
                .iter()
                .map(|(_, entry)| entry)
                .filter(|entry| {
                    matches!(entry, PhpValue::Array(fields)
                        if fields.iter().any(|(k, _)| matches!(k, PhpKey::Str(n) if n == b"notice" || n == b"deprecated_hook")))
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    #[test]
    fn map_meta_cap_replays() {
        let hooks = WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations));
        let mut world: Option<World> = None;
        let mut replayed = 0;
        for step in steps() {
            if step.call == "compat_caps_world" {
                world = Some(World::from_recorded(&from_recorded(&step.returned)));
                continue;
            }
            if step.call != "compat_caps_map" || step.scenario.starts_with("throws") {
                continue;
            }
            let context = step.args.get(3).cloned().unwrap_or(Json::Null);
            if let Json::Object(map) = &context
                && map.keys().any(|k| !APPLIED.contains(&k.as_str()))
            {
                continue;
            }
            let world = world.as_mut().expect("a world before the steps");
            let mut undo_options = Vec::new();
            let mut undo_network = Vec::new();
            let meta_caps_before = world.meta_caps.clone();
            if let Json::Object(map) = &context {
                for (name, value) in map
                    .get("options")
                    .and_then(Json::as_object)
                    .into_iter()
                    .flatten()
                {
                    undo_options.push((
                        name.clone(),
                        world.options.values.borrow().get(name).cloned(),
                    ));
                    world
                        .options
                        .values
                        .borrow_mut()
                        .insert(name.clone(), from_arg(value));
                }
                for (name, value) in map
                    .get("site_options")
                    .and_then(Json::as_object)
                    .into_iter()
                    .flatten()
                {
                    undo_network.push((
                        name.clone(),
                        world.network.values.borrow().get(name).cloned(),
                    ));
                    world
                        .network
                        .values
                        .borrow_mut()
                        .insert(name.clone(), from_arg(value));
                }
                for (cap, to) in map
                    .get("meta_caps")
                    .and_then(Json::as_object)
                    .into_iter()
                    .flatten()
                {
                    world
                        .meta_caps
                        .push((PhpKey::Str(cap.as_bytes().to_vec()), from_arg(to)));
                }
            }
            let cap = from_arg(&step.args[0]);
            let user = world.resolve(&step.args[1]);
            let args: Vec<HookValue> = step.args[2]
                .as_array()
                .expect("args")
                .iter()
                .map(|a| to_hook_value(&world.resolve(a)))
                .collect();
            world.notices.borrow_mut().clear();
            let answer = MapMetaCap::new(ports(world, &hooks)).map(&cap, &user, &args);
            let returned = from_recorded(&step.returned);
            let at_step = format!("{} step {} {:?}", step.scenario, step.index, step.args);
            let answer = from_hook_value(&answer.unwrap_or_else(|e| panic!("{e} at {at_step}")))
                .expect("plain");
            assert_eq!(answer, *at(&returned, "result"), "result at {at_step}");
            assert_eq!(
                *world.notices.borrow(),
                recorded_notices(at(&returned, "log")),
                "notices at {at_step}"
            );
            for (name, before) in undo_options {
                match before {
                    Some(v) => world.options.values.borrow_mut().insert(name, v),
                    None => world.options.values.borrow_mut().remove(&name),
                };
            }
            for (name, before) in undo_network {
                match before {
                    Some(v) => world.network.values.borrow_mut().insert(name, v),
                    None => world.network.values.borrow_mut().remove(&name),
                };
            }
            world.meta_caps = meta_caps_before;
            replayed += 1;
        }
        assert!(
            replayed > 2000,
            "only {replayed} map_meta_cap steps replayed"
        );
    }
}

mod super_and_grants {
    use std::rc::Rc;

    use serde_json::Value as Json;
    use speedyspec_php_serialize::PhpValue;
    use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
    use speedyspec_wp_hooks_memory::MemoryHookStore;
    use speedyspec_wp_users::{
        CapabilityPorts, grant_install_languages, grant_resume_extensions, grant_site_health,
        grant_super_admin, is_super_admin, revoke_super_admin, site_health_needs_check,
        super_admins,
    };

    use super::support::{AsInt, World, at, from_arg, from_recorded, steps};

    fn ports<'a>(
        world: &'a World,
        hooks: &'a WpHookApi,
        global: Option<PhpValue>,
    ) -> CapabilityPorts<'a> {
        CapabilityPorts {
            hooks,
            options: &world.options,
            network: &world.network,
            posts: world,
            terms: world,
            comments: world,
            meta: world,
            file_mods: world,
            constants: world,
            sites: &world.sites,
            users: world,
            translator: world,
            notices: world,
            super_admins: global,
        }
    }

    #[test]
    fn super_admin_steps_replay() {
        let hooks = WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations));
        let mut world: Option<World> = None;
        let mut replayed = 0;
        for step in steps() {
            if step.call == "compat_caps_world" {
                world = Some(World::from_recorded(&from_recorded(&step.returned)));
                continue;
            }
            if step.call != "compat_caps_super" || step.scenario.starts_with("throws") {
                continue;
            }
            let world = world.as_mut().expect("a world");
            let context = step.args.get(2).cloned().unwrap_or(Json::Null);
            let mut global = None;
            let mut restore = None;
            world.current_user = 0;
            if let Json::Object(map) = &context {
                if let Some(v) = map.get("super_admins") {
                    global = Some(from_arg(v));
                }
                if let Some(user) = map.get("user") {
                    world.current_user =
                        super::support::World::resolve(world, user).clone().as_int();
                }
                if let Some(Json::Object(options)) = map.get("site_options") {
                    let (name, value) = options.iter().next().expect("one option");
                    restore = Some((
                        name.clone(),
                        world.network.values.borrow().get(name).cloned(),
                    ));
                    world
                        .network
                        .values
                        .borrow_mut()
                        .insert(name.clone(), from_arg(value));
                }
            }
            let f = step.args[0].as_str().expect("a function");
            let args: Vec<PhpValue> = step.args[1]
                .as_array()
                .expect("args")
                .iter()
                .map(|a| world.resolve(a))
                .collect();
            let arg = args.first().cloned().unwrap_or(PhpValue::Bool(false));
            let p = ports(world, &hooks, global);
            let answer = match f {
                "get_super_admins" => super_admins(&p).expect("get_super_admins"),
                "is_super_admin" => {
                    PhpValue::Bool(is_super_admin(&arg, &p).expect("is_super_admin"))
                }
                "grant_super_admin" => PhpValue::Bool(grant_super_admin(&arg, &p).expect("grant")),
                "revoke_super_admin" => {
                    PhpValue::Bool(revoke_super_admin(&arg, &p).expect("revoke"))
                }
                other => panic!("{other}"),
            };
            let returned = from_recorded(&step.returned);
            let at_step = format!("{} step {} {:?}", step.scenario, step.index, step.args);
            assert_eq!(answer, *at(&returned, "result"), "result at {at_step}");
            if let Some((name, before)) = restore {
                match before {
                    Some(v) => world.network.values.borrow_mut().insert(name, v),
                    None => world.network.values.borrow_mut().remove(&name),
                };
            } else if step.multisite {
                // The stored site_admins after the step, read past the cache, as the recording has it.
                let stored = world
                    .network
                    .values
                    .borrow()
                    .get("site_admins")
                    .cloned()
                    .unwrap_or(PhpValue::Null);
                assert_eq!(
                    stored,
                    *at(&returned, "site_admins"),
                    "site_admins at {at_step}"
                );
            }
            replayed += 1;
        }
        assert!(replayed >= 25, "only {replayed} super-admin steps replayed");
    }

    #[test]
    fn grant_steps_replay() {
        let hooks = WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations));
        let mut world: Option<World> = None;
        let mut replayed = 0;
        for step in steps() {
            if step.call == "compat_caps_world" {
                world = Some(World::from_recorded(&from_recorded(&step.returned)));
                continue;
            }
            if step.call != "compat_caps_grant" {
                continue;
            }
            let world = world.as_ref().expect("a world");
            let allcaps = from_arg(&step.args[1]);
            let answer = match step.args[0].as_str().expect("a function") {
                "wp_maybe_grant_install_languages_cap" => grant_install_languages(allcaps),
                "wp_maybe_grant_resume_extensions_caps" => grant_resume_extensions(allcaps),
                _ => {
                    let ok = site_health_needs_check(&allcaps)
                        && (!world.multisite
                            || is_super_admin(
                                &world.resolve(&step.args[2]),
                                &ports(world, &hooks, None),
                            )
                            .expect("is_super_admin"));
                    grant_site_health(allcaps, ok)
                }
            };
            let returned = from_recorded(&step.returned);
            assert_eq!(
                answer,
                *at(&returned, "result"),
                "{} step {}",
                step.scenario,
                step.index
            );
            replayed += 1;
        }
        assert!(replayed >= 100, "only {replayed} grant steps replayed");
    }
}

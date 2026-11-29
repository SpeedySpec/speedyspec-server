//! The registry rules replayed against WordPress 7.2-RC2's own answers (`compat/taxonomy-registry`, single site):
//! every `register_taxonomy()` step no filter callback changes, run through the rules as `set_props()` runs them,
//! must leave the object WordPress stored, property for property and byte for byte.
//!
//! The steps whose args are a query string or an object are left to the natives' replay (the php crate): parsing
//! them is `wp_parse_args()`, a port the rules call and this test fakes for arrays only.

mod support;

use std::collections::HashMap;

use serde_json::Value as Json;
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy::{
    InitialContext, RegistryPorts, ResolveContext, TaxonomyReader, TaxonomyRegistry, check_name,
    default_labels, merge_filtered_labels, resolve_taxonomy, taxonomy_labels,
};
use speedyspec_wp_taxonomy_contracts::{Notices, Taxonomies, TaxonomyName, TaxonomyState};
use support::{Step, TableFormatting, Untranslated, at, from_arg, from_recorded, plain, steps};

/// The scenarios a filter callback runs in: their steps are the natives' to replay.
fn filtered(all: &[Step]) -> Vec<String> {
    let mut out: Vec<String> = all
        .iter()
        .filter(|s| s.call == "add_filter")
        .map(|s| s.scenario.clone())
        .collect();
    out.dedup();
    out
}

fn context(step: &Step) -> ResolveContext {
    let ctx = step.args.get(3).cloned().unwrap_or(Json::Null);
    ResolveContext {
        is_admin: ctx.get("admin").and_then(Json::as_bool).unwrap_or(false),
        permalink_structure: ctx.get("permalinks").is_some(),
    }
}

/// WordPress's own `sanitize_title_with_dashes()` answers, from the recording: each query var and default slug a
/// step's object holds, by the text it was made from.
fn titles(all: &[Step]) -> HashMap<Vec<u8>, Vec<u8>> {
    let mut out = HashMap::new();
    for step in all.iter().filter(|s| s.call == "compat_tax_register") {
        let report = from_recorded(&step.returned);
        let stored = at(&report, "stored").clone();
        if stored == PhpValue::Null {
            continue;
        }
        let name = to_php_string(&from_arg(&step.args[0]));
        let args = from_arg(&step.args[2]);
        let given_qv = at(&args, "query_var");
        let source = match given_qv {
            PhpValue::Null => Some(name.clone()),
            PhpValue::Str(text) => Some(text.clone()),
            _ => None,
        };
        if let (Some(source), PhpValue::Str(qv)) = (source, at(&stored, "query_var")) {
            out.insert(source, qv.clone());
        }
        if let PhpValue::Str(slug) = at(at(&stored, "rewrite"), "slug")
            && at(at(&args, "rewrite"), "slug") == &PhpValue::Null
        {
            out.insert(name, slug.clone());
        }
    }
    out
}

#[test]
fn register_steps_leave_wordpress_object() {
    let all = steps();
    let filtered = filtered(&all);
    let formatting = TableFormatting {
        titles: titles(&all),
        ..TableFormatting::default()
    };
    let t = Untranslated::default();
    let mut replayed = 0;
    for step in all
        .iter()
        .filter(|s| s.call == "compat_tax_register" && !filtered.contains(&s.scenario))
    {
        let PhpValue::Array(args) = from_arg(&step.args[2]) else {
            continue;
        };
        let where_ = format!("{} step {}", step.scenario, step.index);
        let report = from_recorded(&step.returned);
        if at(&report, "threw") != &PhpValue::Null {
            continue;
        }
        let name = from_arg(&step.args[0]);
        let object_type = from_arg(&step.args[1]);
        let result = at(&report, "result").clone();
        match check_name(&name) {
            Ok(Some(error)) => {
                let wp_error = at(&result, "WP_Error");
                assert_eq!(at(wp_error, "0"), &support::s(error.code()), "{where_}");
                assert_eq!(at(wp_error, "1"), &support::s(error.message()), "{where_}");
                continue;
            }
            Ok(None) => {}
            Err(e) => panic!("{where_}: {e}"),
        }
        let ctx = context(step);
        let mut state =
            resolve_taxonomy(&name, &object_type, args, &ctx, &formatting).expect("resolves");
        let labels = taxonomy_labels(&mut state, &default_labels(&t), &t);
        state.labels = merge_filtered_labels(&labels.defaults, &labels.defaults);
        state.label = match &state.labels {
            PhpValue::Object { properties, .. } => properties
                .iter()
                .find(|(k, _)| *k == PhpKey::Str(b"name".to_vec()))
                .map(|(_, v)| v.clone())
                .unwrap_or(PhpValue::Null),
            _ => PhpValue::Null,
        };
        let ours = plain(&PhpValue::Array(state.properties()));
        let theirs = at(&report, "stored").clone();
        if ours != theirs {
            let (PhpValue::Array(a), PhpValue::Array(b)) = (&ours, &theirs) else {
                panic!("{where_}: {ours:?} != {theirs:?}")
            };
            for ((ka, va), (kb, vb)) in a.iter().zip(b) {
                assert_eq!(ka, kb, "{where_}: property order");
                assert_eq!(va, vb, "{where_}: property {ka:?}");
            }
            assert_eq!(a.len(), b.len(), "{where_}: property count");
        }
        replayed += 1;
    }
    assert!(replayed >= 60, "only {replayed} register steps replayed");
}

/// The registry as WordPress had it after a step that changed it: the step's `keys`, each key's object as before,
/// except the step's own taxonomy, which is its `stored` object (gone when that is null).
fn follow(reg: &TaxonomyRegistry, report: &PhpValue, name: &PhpValue) -> TaxonomyRegistry {
    let own =
        speedyspec_php_serialize::semantics::to_array_key(name).map(|k| TaxonomyName::from_key(&k));
    let mut next = TaxonomyRegistry::default();
    let PhpValue::Array(keys) = at(report, "keys") else {
        return next;
    };
    for (_, key) in keys {
        let key = TaxonomyName::new(to_php_string(key));
        let state = if Some(&key) == own.as_ref() {
            match at(report, "stored") {
                PhpValue::Null => continue,
                stored => TaxonomyState::from_properties(unplain_props(stored)),
            }
        } else {
            match reg.taxonomy(key.as_bytes()).expect("reads") {
                Some(object) => object.state,
                None => continue,
            }
        };
        next.insert(key, state);
    }
    next
}

/// setup.php's plain form back to PHP values: `['class' => …, 'props' => …]` becomes the object again.
fn unplain(value: &PhpValue) -> PhpValue {
    match value {
        PhpValue::Array(items) => {
            let class = at(value, "class");
            let props = at(value, "props");
            if items.len() == 2
                && matches!(class, PhpValue::Str(_))
                && matches!(props, PhpValue::Array(_))
            {
                return PhpValue::Object {
                    class: String::from_utf8_lossy(&to_php_string(class)).into_owned(),
                    properties: unplain_props(props),
                };
            }
            PhpValue::Array(items.iter().map(|(k, v)| (k.clone(), unplain(v))).collect())
        }
        other => other.clone(),
    }
}

fn unplain_props(value: &PhpValue) -> Vec<(PhpKey, PhpValue)> {
    match unplain(value) {
        PhpValue::Array(items) => items,
        _ => Vec::new(),
    }
}

fn initial_context(ctx: &Json) -> (InitialContext, ResolveContext) {
    let flag = |k: &str| ctx.get(k).and_then(Json::as_bool).unwrap_or(false);
    let base = |k: &str| ctx.get(k).map(from_arg).unwrap_or_else(|| support::s(""));
    let permalinks = ctx.get("permalinks").and_then(Json::as_str);
    (
        InitialContext {
            did_init: flag("did_init"),
            post_format_base: support::s("type"),
            category_base: base("category_base"),
            tag_base: base("tag_base"),
            using_index_permalinks: permalinks == Some("index"),
            theme_supports_post_formats: flag("post_formats"),
        },
        ResolveContext {
            is_admin: flag("admin"),
            permalink_structure: permalinks.is_some(),
        },
    )
}

struct Silent;

impl Notices for Silent {
    fn doing_it_wrong(&self, _: &str, _: &str, _: &str) {}
}

#[test]
fn reads_and_initial_match_wordpress() {
    let all = steps();
    let filtered = filtered(&all);
    let formatting = TableFormatting {
        titles: titles(&all),
        ..TableFormatting::default()
    };
    let t = Untranslated::default();
    let ports = RegistryPorts {
        translator: &t,
        formatting: &formatting,
        notices: &Silent,
    };
    let mut reg = TaxonomyRegistry::default();
    let mut scenario = String::new();
    let mut checked = 0;
    for step in &all {
        if step.scenario != scenario {
            scenario = step.scenario.clone();
            reg = TaxonomyRegistry::default();
        }
        if filtered.contains(&step.scenario) {
            continue;
        }
        let where_ = format!("{} step {}", step.scenario, step.index);
        let report = from_recorded(&step.returned);
        let arg = |i: usize| step.args.get(i).map(from_arg).unwrap_or(PhpValue::Null);
        let reader = TaxonomyReader::new(&reg);
        match step.call.as_str() {
            "compat_tax_register" | "compat_tax_register_object" | "compat_tax_unregister" => {
                if at(&report, "threw") == &PhpValue::Null {
                    reg = follow(&reg, &report, &arg(0));
                }
            }
            "compat_tax_for_object_type" => reg = follow(&reg, &report, &arg(1)),
            "compat_tax_mutate" => {
                let prop = to_php_string(&arg(1));
                reg.state_mut(&to_php_string(&arg(0)))
                    .expect("registered")
                    .set(&prop, arg(2));
            }
            "compat_tax_append_type" => {
                let state = reg.state_mut(&to_php_string(&arg(0))).expect("registered");
                let mut types =
                    speedyspec_php_serialize::semantics::to_array(state.object_type.clone());
                let next = types.iter().filter_map(|(k, _)| match k {
                    PhpKey::Int(i) => Some(*i + 1),
                    PhpKey::Str(_) => None,
                });
                let next = next.max().unwrap_or(0);
                types.push((PhpKey::Int(next), arg(1)));
                state.object_type = PhpValue::Array(types);
            }
            "compat_tax_relabel" => {
                let state = reg.state_mut(&to_php_string(&arg(0))).expect("registered");
                if let PhpValue::Object { properties, .. } = &mut state.labels {
                    speedyspec_php_serialize::semantics::set(properties, "name", arg(1));
                }
            }
            "compat_tax_list" => {
                let args = match arg(0) {
                    PhpValue::Array(items) => items,
                    _ => Vec::new(),
                };
                let output = step
                    .args
                    .get(1)
                    .map(from_arg)
                    .unwrap_or(support::s("names"));
                let op = step.args.get(2).map(from_arg).unwrap_or(support::s("and"));
                let found = reader.list(&args, &op).expect("lists");
                let ours = if output == support::s("names") {
                    PhpValue::Array(
                        found
                            .iter()
                            .map(|n| {
                                let state = reg.taxonomy(n.as_bytes()).unwrap().unwrap().state;
                                (n.key(), state.name)
                            })
                            .collect(),
                    )
                } else {
                    support::list(found.iter().map(|n| key_value(&n.key())).collect())
                };
                assert_eq!(&ours, at(&report, "result"), "{where_}");
                checked += 1;
            }
            "compat_tax_object" => {
                let what = arg(0);
                if matches!(&what, PhpValue::Array(items) if items.iter().any(|(k, _)| matches!(k, PhpKey::Str(_))))
                {
                    continue;
                }
                let types = speedyspec_php_serialize::semantics::to_array(what);
                let types: Vec<PhpValue> = types.into_iter().map(|(_, v)| v).collect();
                let found = reader.object_taxonomies(&types).expect("reads");
                let ours = support::list(found.iter().map(|n| key_value(&n.key())).collect());
                assert_eq!(&ours, at(&report, "result"), "{where_}");
                checked += 1;
            }
            "compat_tax_exists" => {
                assert_eq!(
                    PhpValue::Bool(reader.exists(&arg(0)).unwrap()),
                    report,
                    "{where_}"
                );
                checked += 1;
            }
            "compat_tax_hierarchical" => {
                assert_eq!(reader.is_hierarchical(&arg(0)).unwrap(), report, "{where_}");
                checked += 1;
            }
            "compat_tax_viewable" if !matches!(arg(0), PhpValue::Array(_)) => {
                assert_eq!(reader.is_viewable(&arg(0)).unwrap(), report, "{where_}");
                checked += 1;
            }
            "compat_tax_initial" => {
                let ctx = step.args.first().cloned().unwrap_or(Json::Null);
                let (initial, resolve) = initial_context(&ctx);
                let built = TaxonomyRegistry::with_initial(&initial, &resolve, &ports);
                let PhpValue::Array(objects) = at(&report, "objects") else {
                    panic!("{where_}: no objects")
                };
                let ours = names_of(&built);
                let theirs: Vec<Vec<u8>> = objects.iter().map(|(k, _)| key_bytes(k)).collect();
                assert_eq!(ours, theirs, "{where_}: keys");
                for (k, stored) in objects {
                    let state = built.taxonomy(&key_bytes(k)).unwrap().unwrap().state;
                    assert_eq!(
                        &plain(&PhpValue::Array(state.properties())),
                        stored,
                        "{where_}: {}",
                        String::from_utf8_lossy(&key_bytes(k))
                    );
                }
                reg = built;
                checked += 1;
            }
            _ => {}
        }
    }
    assert!(checked >= 50, "only {checked} reads checked");
}

fn key_value(key: &PhpKey) -> PhpValue {
    match key {
        PhpKey::Int(i) => PhpValue::Int(*i),
        PhpKey::Str(s) => PhpValue::Str(s.clone()),
    }
}

fn key_bytes(key: &PhpKey) -> Vec<u8> {
    match key {
        PhpKey::Int(i) => i.to_string().into_bytes(),
        PhpKey::Str(s) => s.clone(),
    }
}

fn names_of(reg: &TaxonomyRegistry) -> Vec<Vec<u8>> {
    reg.taxonomies()
        .unwrap()
        .into_iter()
        .map(|t| t.name.as_bytes().to_vec())
        .collect()
}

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
    ResolveContext, check_name, default_labels, merge_filtered_labels, resolve_taxonomy,
    taxonomy_labels,
};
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

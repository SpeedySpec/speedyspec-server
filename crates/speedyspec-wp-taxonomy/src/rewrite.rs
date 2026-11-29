//! The calls `WP_Taxonomy::add_rewrite_rules()` and `remove_rewrite_rules()` make (class-wp-taxonomy.php
//! L496-L538, WordPress 7.2-RC2), as values: the `Rewrite` port makes them.

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{get, to_php_string};
use speedyspec_wp_taxonomy_contracts::TaxonomyState;

use crate::ResolveContext;
use crate::labels::truthy;

/// The rewrite calls of one step, `None` where WordPress makes none.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RewriteSteps {
    /// The query var to add (`$wp->add_query_var()`, only when there is a `$wp`) or remove.
    pub query_var: Option<PhpValue>,
    /// `add_rewrite_tag( $tag, $regex, $query )`; on removal only the tag is set.
    pub tag: Option<(Vec<u8>, Vec<u8>, Vec<u8>)>,
    /// `add_permastruct( $name, $struct, $args )`; on removal only the name is set.
    pub permastruct: Option<(Vec<u8>, Vec<u8>, PhpValue)>,
}

fn entry(value: &PhpValue, name: &str) -> PhpValue {
    match value {
        PhpValue::Array(items) => get(items, name).cloned().unwrap_or(PhpValue::Null),
        _ => PhpValue::Null,
    }
}

fn tag(name: &[u8]) -> Vec<u8> {
    [&b"%"[..], name, b"%"].concat()
}

/// `add_rewrite_rules()`: the query var when it is not `false`, and, when `rewrite` is not `false` in the admin or
/// with a permalink structure, the term tag (`(.+?)` when both the taxonomy and its rewrite are hierarchical,
/// `([^/]+)` otherwise) and the permastruct `"{slug}/%{name}%"`.
pub fn add_rewrite_steps(state: &TaxonomyState, ctx: &ResolveContext) -> RewriteSteps {
    let mut steps = RewriteSteps {
        query_var: (state.query_var != PhpValue::Bool(false)).then(|| state.query_var.clone()),
        ..RewriteSteps::default()
    };
    if state.rewrite != PhpValue::Bool(false) && (ctx.is_admin || ctx.permalink_structure) {
        let name = to_php_string(&state.name);
        let regex: &[u8] =
            if truthy(&state.hierarchical) && truthy(&entry(&state.rewrite, "hierarchical")) {
                b"(.+?)"
            } else {
                b"([^/]+)"
            };
        let query = if truthy(&state.query_var) {
            [to_php_string(&state.query_var), b"=".to_vec()].concat()
        } else {
            [&b"taxonomy="[..], &name, b"&term="].concat()
        };
        steps.tag = Some((tag(&name), regex.to_vec(), query));
        let structure = [
            to_php_string(&entry(&state.rewrite, "slug")),
            b"/".to_vec(),
            tag(&name),
        ]
        .concat();
        steps.permastruct = Some((name, structure, state.rewrite.clone()));
    }
    steps
}

/// `remove_rewrite_rules()`: the query var when it is not `false`, and the tag and permastruct when `rewrite` is
/// not `false`.
pub fn remove_rewrite_steps(state: &TaxonomyState) -> RewriteSteps {
    let mut steps = RewriteSteps {
        query_var: (state.query_var != PhpValue::Bool(false)).then(|| state.query_var.clone()),
        ..RewriteSteps::default()
    };
    if state.rewrite != PhpValue::Bool(false) {
        let name = to_php_string(&state.name);
        steps.tag = Some((tag(&name), Vec::new(), Vec::new()));
        steps.permastruct = Some((name, Vec::new(), PhpValue::Null));
    }
    steps
}

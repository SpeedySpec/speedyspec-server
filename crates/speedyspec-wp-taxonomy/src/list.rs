//! `wp_filter_object_list()`'s filter over the registry, `WP_List_Util::filter()` (class-wp-list-util.php,
//! WordPress 7.2-RC2).

use speedyspec_php_serialize::semantics::{loose_eq, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{FieldRow, TaxonomyName};

/// How the arguments must match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOperator {
    /// Every argument matches.
    And,
    /// At least one matches.
    Or,
    /// None matches.
    Not,
}

/// `strtoupper( $operator )` among `AND`, `OR` and `NOT`; `None` for any other, which matches nothing.
pub fn filter_operator(op: &PhpValue) -> Option<FilterOperator> {
    match to_php_string(op).to_ascii_uppercase().as_slice() {
        b"AND" => Some(FilterOperator::And),
        b"OR" => Some(FilterOperator::Or),
        b"NOT" => Some(FilterOperator::Not),
        _ => None,
    }
}

/// `WP_List_Util::filter( $args, $operator )` over taxonomy objects: each row holds the properties `args` names,
/// in `args`' order, as [`Taxonomies::fields`](speedyspec_wp_taxonomy_contracts::Taxonomies::fields) gives them. A
/// property matches when it is set and PHP 8's `==` holds. Empty `args` match every taxonomy, whatever the
/// operator; an unknown operator (`None`) matches none.
pub fn matching(
    rows: &[FieldRow],
    args: &[(PhpKey, PhpValue)],
    op: Option<FilterOperator>,
) -> Vec<TaxonomyName> {
    if args.is_empty() {
        return rows.iter().map(|(name, _)| name.clone()).collect();
    }
    let Some(op) = op else {
        return Vec::new();
    };
    rows.iter()
        .filter(|(_, values)| {
            let matched = args
                .iter()
                .zip(values)
                .filter(|((_, wanted), value)| value.as_ref().is_some_and(|v| loose_eq(wanted, v)))
                .count();
            match op {
                FilterOperator::And => matched == args.len(),
                FilterOperator::Or => matched > 0,
                FilterOperator::Not => matched == 0,
            }
        })
        .map(|(name, _)| name.clone())
        .collect()
}

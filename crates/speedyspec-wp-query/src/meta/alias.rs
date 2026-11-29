//! `WP_Meta_Query::find_compatible_table_alias()` (class-wp-meta-query.php L862-L906): a sibling's join this clause
//! can share, then the `meta_query_find_compatible_table_alias` filter.

use speedyspec_php_serialize::semantics::{get, isset};
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks_contracts::{Count, HookApi, HookName, HookValue};
use speedyspec_wp_query_contracts::{MetaQueryState, ObjectStrings, QueryError};

use super::{MetaQueryThis, hook_error};
use crate::php::{identical, non_word_to_underscore, strtoupper, truthy, type_error};
use crate::walk::interpolate;

/// The compares clauses joined by `OR` share a join with (L848): the "positive" ones.
const OR_COMPATIBLE: [&[u8]; 10] = [
    b"=", b"IN", b"BETWEEN", b"LIKE", b"REGEXP", b"RLIKE", b">", b">=", b"<", b"<=",
];

/// The compares clauses joined by `AND` share a join with when they share a key (L852): the "negative" ones.
const AND_SAME_KEY_COMPATIBLE: [&[u8]; 3] = [b"!=", b"NOT IN", b"NOT LIKE"];

/// The clause's parent, as WordPress's reference semantics show it to the clause.
///
/// `get_sql_for_query()` walks its query by reference (L462), so the parent `get_sql_for_clause()` receives holds
/// this very clause as it is being changed: `Own(i)` names the slot that reads as `clause`. A caller of the public
/// method passes a parent apart from the clause: `Apart`.
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    Own(usize),
    Apart,
}

/// The parent's items with `clause` in its own slot.
pub(crate) fn parent_view(
    parent: &[(PhpKey, PhpValue)],
    slot: Slot,
    clause: &PhpValue,
) -> Vec<(PhpKey, PhpValue)> {
    let mut items = parent.to_vec();
    if let Slot::Own(i) = slot
        && let Some(entry) = items.get_mut(i)
    {
        entry.1 = clause.clone();
    }
    items
}

/// `$value['name']` of an array; null for anything else, as an undefined offset reads.
fn field<'a>(value: &'a PhpValue, name: &str) -> &'a PhpValue {
    match value {
        PhpValue::Array(items) => get(items, name).unwrap_or(&PhpValue::Null),
        _ => &PhpValue::Null,
    }
}

/// `preg_replace( '/\W/', '_', $alias )` (L890): every non-word byte of a string made `_`; an array's entries
/// each so (PHP's `array|string` subject); a `Stringable` object its `__toString()` so; any other object the
/// `TypeError`.
fn word_alias(strings: &dyn ObjectStrings, alias: &PhpValue) -> Result<PhpValue, QueryError> {
    let error = || type_error("preg_replace", 3, "subject", "array|string", alias);
    Ok(match alias {
        PhpValue::Array(items) => PhpValue::Array(
            items
                .iter()
                .map(|(k, v)| {
                    Ok((
                        k.clone(),
                        PhpValue::Str(non_word_to_underscore(&interpolate(strings, v)?)),
                    ))
                })
                .collect::<Result<_, QueryError>>()?,
        ),
        PhpValue::Enum { .. } => return Err(error()),
        PhpValue::Object { .. } | PhpValue::Custom { .. } => PhpValue::Str(non_word_to_underscore(
            &strings.to_string(alias)?.ok_or_else(error)?,
        )),
        other => PhpValue::Str(non_word_to_underscore(
            &speedyspec_php_serialize::semantics::to_php_string(other),
        )),
    })
}

/// The search of L863-L903, before the filter: the first first-order sibling (`this` decides which are) with an
/// alias whose compare and this clause's are both compatible under the parent's relation, its alias with non-word
/// characters made `_`.
fn sibling_alias(
    strings: &dyn ObjectStrings,
    this: &dyn MetaQueryThis,
    state: &mut MetaQueryState,
    clause: &PhpValue,
    parent: &[(PhpKey, PhpValue)],
    slot: Slot,
) -> Result<Option<PhpValue>, QueryError> {
    let relation_is_or =
        get(parent, "relation").is_some_and(|r| *r == PhpValue::Str(b"OR".to_vec()));
    for (i, (_, sibling)) in parent.iter().enumerate() {
        let sibling = match slot {
            Slot::Own(own) if own == i => clause,
            _ => sibling,
        };
        // If the sibling has no alias yet, there's nothing to check.
        if !truthy(field(sibling, "alias")) {
            continue;
        }
        // We're only interested in siblings that are first-order clauses.
        if !matches!(sibling, PhpValue::Array(_)) || !this.is_first_order_clause(state, sibling)? {
            continue;
        }
        let compatible: &[&[u8]] = if relation_is_or {
            &OR_COMPATIBLE
        } else if let (PhpValue::Array(s), PhpValue::Array(c)) = (sibling, clause)
            && let (Some(sibling_key), Some(clause_key)) = (isset(s, "key"), isset(c, "key"))
            && identical(sibling_key, clause_key)
        {
            &AND_SAME_KEY_COMPATIBLE
        } else {
            &[]
        };
        let clause_compare = strtoupper(strings, field(clause, "compare"))?;
        let sibling_compare = strtoupper(strings, field(sibling, "compare"))?;
        if compatible.contains(&clause_compare.as_slice())
            && compatible.contains(&sibling_compare.as_slice())
        {
            return Ok(Some(word_alias(strings, field(sibling, "alias"))?));
        }
    }
    Ok(None)
}

/// `find_compatible_table_alias( $clause, $parent_query )` (L862): the sibling search, then
/// `apply_filters( 'meta_query_find_compatible_table_alias', $alias, $clause, $parent_query, $this )` (L905), with
/// `this.owner()` as `$this`. `None` where WordPress returns `false`; any other answer as the filter gave it, as
/// WordPress stores it in the clause.
pub(crate) fn find_compatible_table_alias(
    hooks: &dyn HookApi,
    strings: &dyn ObjectStrings,
    this: &dyn MetaQueryThis,
    state: &mut MetaQueryState,
    clause: &PhpValue,
    parent: &[(PhpKey, PhpValue)],
    slot: Slot,
) -> Result<Option<PhpValue>, QueryError> {
    let alias = sibling_alias(strings, this, state, clause, parent, slot)?;
    let owner = this.owner();
    let hook = HookName::from("meta_query_find_compatible_table_alias");
    if hooks
        .skip_if_empty(&hook, Count::Filters)
        .map_err(hook_error)?
    {
        return Ok(alias);
    }
    let value = match &alias {
        Some(a) => to_hook_value(a),
        None => HookValue::Bool(false),
    };
    let parent = PhpValue::Array(parent_view(parent, slot, clause));
    let mut value = Some(value);
    let filtered = this.expose(state, &mut || {
        hooks
            .apply_filters(
                &hook,
                value.take().unwrap_or(HookValue::Null),
                vec![to_hook_value(clause), to_hook_value(&parent), owner.clone()],
            )
            .map_err(hook_error)
    })?;
    // The PHP decorator carries every PHP value as one; only a value from outside PHP cannot be read, and PHP has
    // no such value to store as the alias.
    match from_hook_value(&filtered) {
        Ok(PhpValue::Bool(false)) => Ok(None),
        Ok(other) => Ok(Some(other)),
        Err(_) => Err(QueryError::Hook(
            "the meta_query_find_compatible_table_alias filter answered a value that is not PHP's"
                .into(),
        )),
    }
}

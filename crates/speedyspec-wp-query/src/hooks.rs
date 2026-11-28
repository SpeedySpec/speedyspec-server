//! The filters both query classes fire, through the hooks contract.

use speedyspec_wp_hooks_contracts::{Count, HookApi, HookError, HookName, HookValue};
use speedyspec_wp_query_contracts::QueryError;

/// A failed hook callback, as the query contracts report it.
pub(crate) fn hook_error(e: HookError) -> QueryError {
    QueryError::Hook(e.message)
}

/// `apply_filters( $hook, $value, ...$args )`, skipped when nothing is hooked.
pub(crate) fn apply_filters(
    hooks: &dyn HookApi,
    hook: &str,
    value: HookValue,
    args: Vec<HookValue>,
) -> Result<HookValue, QueryError> {
    let hook = HookName::from(hook);
    if hooks
        .skip_if_empty(&hook, Count::Filters)
        .map_err(hook_error)?
    {
        return Ok(value);
    }
    hooks.apply_filters(&hook, value, args).map_err(hook_error)
}
